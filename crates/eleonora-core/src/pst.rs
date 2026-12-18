//! Outlook's data files, .pst and .ost, read for importing ([MS-PST]).
//!
//! Three layers, read only: the node database (a file of pages and blocks found through two
//! B-trees: nodes by their id, blocks by theirs), the lists and tables inside a node (a heap, a
//! B-tree on the heap, property contexts, table contexts), and the messages built from those.
//! Every layout Outlook has written is read: ANSI files (Outlook 97 to 2002), Unicode files
//! (2003 on), and the Unicode files with 4 KB pages and compressed blocks that Outlook 2013 and
//! later write as .ost files. Blocks may be encoded (Outlook's "compressible encryption" or its
//! older "high encryption"): both are decoded. A password on a .pst file isn't a real lock (the
//! file isn't encrypted by it), so such files are read too.
//!
//! A message is read into `fts::Item` (properties, recipients, attachments, messages inside), the
//! shape an Exchange export and a .msg file become, and written as MIME by the same code
//! (`msg_read::item_to_eml`), so a message from a .pst comes out as one dragged out of Outlook does.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::{Error, IoContext, Result};
use crate::fts::{Attachment, Item, Name, Prop, Props, Value};

/// What `item_to_eml` says a message was made from.
pub const MADE_FROM: &str = "Outlook data file (.pst / .ost)";

/// Messages inside messages inside messages… stop here.
const MAX_DEPTH: usize = 12;
/// Rows, recipients, attachments, and values in a list: at most this many (a damaged file can
/// claim billions).
const MAX_ITEMS: usize = 1_000_000;

// ----------------------------------------------------------------------------- the file

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    /// Outlook 97 to 2002: 4-byte ids, 512-byte pages.
    Ansi,
    /// Outlook 2003 on: 8-byte ids, 512-byte pages.
    Unicode,
    /// Outlook 2013 on (.ost files): 8-byte ids, 4 KB pages, blocks that may be compressed.
    Unicode4k,
}

impl Format {
    fn id_size(self) -> usize {
        if self == Format::Ansi { 4 } else { 8 }
    }
    fn page_size(self) -> usize {
        if self == Format::Unicode4k { 4096 } else { 512 }
    }
}

/// An open .pst or .ost file.
pub struct Pst {
    data: memmap2::Mmap,
    format: Format,
    crypt: u8,
    nbt_root: u64,
    bbt_root: u64,
    names: HashMap<u16, ([u8; 16], Name)>,
    path: PathBuf,
}

/// A folder of the file, as found in its tree.
#[derive(Clone, Debug)]
pub struct Folder {
    /// The folder's node id (what `messages` takes).
    pub nid: u32,
    /// Its path from the top of the file's mail ("Inbox/Clients"), "/" between levels.
    pub path: String,
    /// Outlook's kind of folder ("IPF.Note" for mail, "IPF.Appointment", "IPF.Contact"…; "" when
    /// the folder doesn't say, which Outlook treats as mail).
    pub class: String,
    /// Items in it, as its contents table lists them.
    pub items: u64,
    /// How many of them Outlook counts unread.
    pub unread: u64,
}

impl Folder {
    /// Holds mail (and what goes with it: meeting requests, receipts, posts).
    pub fn is_mail(&self) -> bool {
        let c = self.class.to_ascii_lowercase();
        c.is_empty() || c.starts_with("ipf.note") || c.starts_with("ipf.imap") || c == "ipf"
    }
}

fn bad(what: impl std::fmt::Display) -> Error {
    Error::Other(format!("this isn't an Outlook data file Eleonora can read ({what})"))
}

/// Whether these are the first bytes of a .pst or .ost file.
pub fn looks_like_pst(bytes: &[u8]) -> bool {
    bytes.starts_with(b"!BDN")
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

impl Pst {
    pub fn open(path: &Path) -> Result<Pst> {
        let file = std::fs::File::open(path).context(|| format!("opening {}", path.display()))?;
        // (std opens files letting others read and write them: a .ost Outlook has open can be read)
        let data = unsafe { memmap2::Mmap::map(&file) }.context(|| format!("reading {}", path.display()))?;
        Pst::from_map(data, path)
    }

    fn from_map(data: memmap2::Mmap, path: &Path) -> Result<Pst> {
        if !looks_like_pst(&data) {
            return Err(bad("it doesn't start as one"));
        }
        let version = u16_at(&data, 10).ok_or_else(|| bad("it's too short"))?;
        let format = match version {
            14 | 15 => Format::Ansi,
            23 => Format::Unicode,
            36 => Format::Unicode4k,
            v => return Err(bad(format!("its format number {v} is one Eleonora doesn't know"))),
        };
        let (nbt_root, bbt_root, crypt) = match format {
            Format::Ansi => (
                u32_at(&data, 188).map(u64::from),
                u32_at(&data, 196).map(u64::from),
                data.get(461).copied(),
            ),
            _ => (u64_at(&data, 224), u64_at(&data, 240), data.get(513).copied()),
        };
        let (Some(nbt_root), Some(bbt_root), Some(crypt)) = (nbt_root, bbt_root, crypt) else {
            return Err(bad("its header is cut short"));
        };
        if !matches!(crypt, 0..=2 | 0x10) {
            return Err(bad(format!("its blocks are encoded a way Eleonora doesn't know ({crypt})")));
        }
        let mut pst = Pst { data, format, crypt, nbt_root, bbt_root, names: HashMap::new(), path: path.to_path_buf() };
        pst.names = pst.read_names();
        Ok(pst)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    // ------------------------------------------------------------------------- the two B-trees

    fn page(&self, offset: u64) -> Result<&[u8]> {
        let at = usize::try_from(offset).map_err(|_| bad("a page lies past the end"))?;
        self.data.get(at..at + self.format.page_size()).ok_or_else(|| bad("a page lies past the end"))
    }

    /// (entry count, entry size, level) of a B-tree page.
    fn page_info(&self, page: &[u8]) -> (usize, usize, u8) {
        match self.format {
            Format::Ansi => (page[496] as usize, page[498] as usize, page[499]),
            Format::Unicode => (page[488] as usize, page[490] as usize, page[491]),
            Format::Unicode4k => (u16_at(page, 4056).unwrap_or(0) as usize, page[4060] as usize, page[4061]),
        }
    }

    fn id_at(&self, b: &[u8], at: usize) -> u64 {
        match self.format {
            Format::Ansi => u32_at(b, at).map(u64::from).unwrap_or(0),
            _ => u64_at(b, at).unwrap_or(0),
        }
    }

    /// The leaf entry of the B-tree at `root` whose key is `key`.
    fn find(&self, root: u64, key: u64) -> Result<Option<Vec<u8>>> {
        let w = self.format.id_size();
        let mut offset = root;
        for _ in 0..16 {
            let page = self.page(offset)?;
            let (count, size, level) = self.page_info(page);
            if size == 0 || count * size > page.len() {
                return Err(bad("a B-tree page is damaged"));
            }
            let entries: Vec<&[u8]> = (0..count).map(|i| &page[i * size..(i + 1) * size]).collect();
            if level == 0 {
                return Ok(entries.into_iter().find(|e| self.id_at(e, 0) == key).map(|e| e.to_vec()));
            }
            // the last entry whose key is at most the one looked for
            let at = entries.partition_point(|e| self.id_at(e, 0) <= key);
            if at == 0 {
                return Ok(None);
            }
            offset = self.id_at(entries[at - 1], 2 * w);
        }
        Err(bad("its B-tree is deeper than any Outlook makes"))
    }

    /// A node's (data block, subnode block).
    fn node(&self, nid: u32) -> Result<Option<(u64, u64)>> {
        let w = self.format.id_size();
        Ok(self.find(self.nbt_root, u64::from(nid))?.map(|e| (self.id_at(&e, w), self.id_at(&e, 2 * w))))
    }

    /// A block's bytes, decoded and inflated.
    fn block(&self, bid: u64) -> Result<Vec<u8>> {
        let w = self.format.id_size();
        let key = bid & !1;
        let entry = self.find(self.bbt_root, key)?.ok_or_else(|| bad(format!("block {key:#x} is missing")))?;
        let offset = self.id_at(&entry, w) as usize;
        let size = u16_at(&entry, 2 * w).unwrap_or(0) as usize;
        let inflated = if self.format == Format::Unicode4k { u16_at(&entry, 2 * w + 2).unwrap_or(0) as usize } else { size };
        let stored = self.data.get(offset..offset + size).ok_or_else(|| bad("a block lies past the end"))?;
        let internal = bid & 2 != 0;
        let decode = |bytes: &mut Vec<u8>| {
            if !internal {
                self.decode(bytes, bid);
            }
        };
        if inflated > size {
            // compressed with zlib (Outlook 2013's .ost files); encoded first or after, whichever
            // it is: the zlib header says
            let mut bytes = stored.to_vec();
            if bytes.first() != Some(&0x78) {
                decode(&mut bytes);
                return inflate(&bytes, inflated);
            }
            let mut out = inflate(&bytes, inflated)?;
            decode(&mut out);
            return Ok(out);
        }
        let mut bytes = stored.to_vec();
        decode(&mut bytes);
        Ok(bytes)
    }

    fn decode(&self, bytes: &mut [u8], bid: u64) {
        match self.crypt {
            1 => permute(bytes),
            2 => cyclic(bytes, bid as u32),
            _ => {}
        }
    }

    /// The data blocks of a node, in order (an XBLOCK / XXBLOCK lists them).
    fn blocks(&self, bid: u64, depth: usize) -> Result<Vec<Vec<u8>>> {
        if bid == 0 {
            return Ok(Vec::new());
        }
        let block = self.block(bid)?;
        if bid & 2 == 0 {
            return Ok(vec![block]);
        }
        if depth > 2 || block.first() != Some(&1) {
            return Err(bad("a block list is damaged"));
        }
        let count = u16_at(&block, 2).unwrap_or(0) as usize;
        let w = self.format.id_size();
        let mut out = Vec::new();
        for i in 0..count.min(MAX_ITEMS) {
            let child = self.id_at(&block, 8 + i * w);
            out.extend(self.blocks(child, depth + 1)?);
        }
        Ok(out)
    }

    /// The subnodes under a node's subnode block: nid → (data block, subnode block).
    fn subnodes(&self, bid: u64, into: &mut HashMap<u32, (u64, u64)>, depth: usize) -> Result<()> {
        if bid == 0 {
            return Ok(());
        }
        if depth > 4 {
            return Err(bad("a subnode tree is too deep"));
        }
        let block = self.block(bid)?;
        if block.first() != Some(&2) {
            return Err(bad("a subnode list is damaged"));
        }
        let level = block[1];
        let count = u16_at(&block, 2).unwrap_or(0) as usize;
        let w = self.format.id_size();
        let start = if self.format == Format::Ansi { 4 } else { 8 };
        let entry = if level == 0 { 3 * w } else { 2 * w };
        for i in 0..count.min(MAX_ITEMS) {
            let at = start + i * entry;
            if at + entry > block.len() {
                break;
            }
            let nid = self.id_at(&block, at) as u32;
            if level == 0 {
                into.insert(nid, (self.id_at(&block, at + w), self.id_at(&block, at + 2 * w)));
            } else {
                self.subnodes(self.id_at(&block, at + w), into, depth + 1)?;
            }
        }
        Ok(())
    }

    /// A node and its subnodes, ready to read.
    fn open_node(&self, data: u64, sub: u64) -> Result<Node> {
        let mut subs = HashMap::new();
        self.subnodes(sub, &mut subs, 0)?;
        Ok(Node { blocks: self.blocks(data, 0)?, subs, wide: self.format == Format::Unicode4k })
    }

    fn top_node(&self, nid: u32) -> Result<Node> {
        let (data, sub) = self.node(nid)?.ok_or_else(|| bad(format!("node {nid:#x} is missing")))?;
        self.open_node(data, sub)
    }

    // ------------------------------------------------------------------------- folders

    /// Every folder under the top of the file's mail, depth first.
    pub fn folders(&self) -> Result<Vec<Folder>> {
        let top = self.mail_top()?;
        let mut out = Vec::new();
        self.walk(top, "", &mut out, 0)?;
        Ok(out)
    }

    /// The folder holding the mail ("Top of Personal Folders" / "Top of Outlook data file"):
    /// the message store names it; else the root's one child that starts "Top of".
    fn mail_top(&self) -> Result<u32> {
        const ROOT: u32 = 0x122;
        if let Ok(store) = self.top_node(0x21)
            && let Ok(props) = self.props(&store, 0)
            && let Some(Value::Bytes(id)) = props.get(0x35E0)
            && id.len() >= 24
        {
            let nid = u32::from_le_bytes([id[20], id[21], id[22], id[23]]);
            if nid & 0x1F == 0x02 && self.node(nid)?.is_some() {
                return Ok(nid);
            }
        }
        // a .pst: "Top of Personal Folders" / "Top of Outlook data file"; an Exchange .ost:
        // "Root - Mailbox/IPM_SUBTREE" (never the public folders' "Root - Public")
        let name = |nid: u32| -> String {
            self.top_node(nid).ok().and_then(|n| self.props(&n, 0).ok()).and_then(|p| p.text(0x3001).map(str::to_ascii_lowercase)).unwrap_or_default()
        };
        let top = self.children(ROOT)?;
        if let Some(&child) = top.iter().find(|&&c| name(c).starts_with("top of")) {
            return Ok(child);
        }
        for &child in top.iter().filter(|&&c| !name(c).contains("public")) {
            if let Some(&inner) = self.children(child)?.iter().find(|&&c| name(c) == "ipm_subtree") {
                return Ok(inner);
            }
        }
        Ok(ROOT)
    }

    /// A folder's subfolders (from its hierarchy table).
    fn children(&self, folder: u32) -> Result<Vec<u32>> {
        let table = (folder & !0x1F) | 0x0D;
        match self.node(table)? {
            Some((data, sub)) => self.row_ids(&self.open_node(data, sub)?),
            None => Ok(Vec::new()),
        }
    }

    fn walk(&self, folder: u32, path: &str, out: &mut Vec<Folder>, depth: usize) -> Result<()> {
        if depth > 64 {
            return Ok(());
        }
        for child in self.children(folder)? {
            // (search folders hold no mail of their own)
            if child & 0x1F != 0x02 {
                continue;
            }
            let Ok(node) = self.top_node(child) else { continue };
            let props = self.props(&node, 0).unwrap_or_default();
            let name = props.text(0x3001).unwrap_or("(no name)").replace('/', "-");
            let here = if path.is_empty() { name } else { format!("{path}/{name}") };
            let items = self.messages(child).map(|m| m.len() as u64).unwrap_or(0);
            out.push(Folder { nid: child, path: here.clone(), class: props.text(0x3613).unwrap_or("").to_string(), items, unread: props.int(0x3603).unwrap_or(0).max(0) as u64 });
            self.walk(child, &here, out, depth + 1)?;
        }
        Ok(())
    }

    /// The messages of a folder (their node ids, from its contents table), in the table's order.
    pub fn messages(&self, folder: u32) -> Result<Vec<u32>> {
        let table = (folder & !0x1F) | 0x0E;
        match self.node(table)? {
            Some((data, sub)) => self.row_ids(&self.open_node(data, sub)?),
            None => Ok(Vec::new()),
        }
    }

    // ------------------------------------------------------------------------- messages

    /// A message as an internet message (MIME).
    pub fn message_mime(&self, nid: u32) -> Result<Vec<u8>> {
        Ok(crate::msg_read::item_to_eml(self.message(nid)?, MADE_FROM))
    }

    /// A message as an internet message, with the marks Outlook kept (unread, replied,
    /// forwarded: `msg_read::outlook_marks`).
    pub fn message_mime_marked(&self, nid: u32) -> Result<(Vec<u8>, i64)> {
        let item = self.message(nid)?;
        let marks = crate::msg_read::outlook_marks(&item.props);
        Ok((crate::msg_read::item_to_eml(item, MADE_FROM), marks))
    }

    /// A message's Message-ID (without its angle brackets), read from its properties alone.
    pub fn message_id(&self, nid: u32) -> Option<String> {
        let node = self.top_node(nid).ok()?;
        let props = self.props(&node, 0).ok()?;
        props.text(0x1035).and_then(crate::import_survey::clean_id)
    }

    pub fn message(&self, nid: u32) -> Result<Item> {
        let node = self.top_node(nid)?;
        self.read_message(&node, 0)
    }

    fn read_message(&self, node: &Node, depth: usize) -> Result<Item> {
        if depth > MAX_DEPTH {
            return Err(bad("messages inside messages go too deep"));
        }
        let props = self.props(node, 0)?;
        let codepage = props.int(0x3FFD).map(|c| c as u32);
        let props = if codepage.is_some_and(|c| c != 1252) { self.props(node, codepage.unwrap_or(1252))? } else { props };
        let cp = codepage.unwrap_or(1252);
        let mut item = Item { props, recipients: Vec::new(), attachments: Vec::new() };
        // recipients (subnode 0x692) and attachments (0x671), both tables
        if let Some(&(data, sub)) = node.subs.get(&0x692) {
            let table = self.open_node(data, sub)?;
            item.recipients = self.table_rows(&table, cp)?;
        }
        if let Some(&(data, sub)) = node.subs.get(&0x671) {
            let table = self.open_node(data, sub)?;
            for row in self.table_rows(&table, cp)? {
                let Some(Value::Int(id)) = row.get(0x67F2) else { continue };
                let Some(&(data, sub)) = node.subs.get(&(*id as u32)) else { continue };
                let attach = self.open_node(data, sub)?;
                item.attachments.push(self.read_attachment(&attach, cp, depth)?);
            }
        }
        Ok(item)
    }

    fn read_attachment(&self, node: &Node, cp: u32, depth: usize) -> Result<Attachment> {
        let mut props = self.props(node, cp)?;
        let mut embedded = None;
        // a message inside: an object value naming the subnode that holds it
        if let Some(raw) = self.raw_value(node, 0x3701)?
            && raw.0 == 0x000D
            && let Some(sub_nid) = u32_at(&raw.1, 0)
            && let Some(&(data, sub)) = node.subs.get(&sub_nid)
        {
            let inner = self.open_node(data, sub)?;
            embedded = Some(Box::new(self.read_message(&inner, depth + 1)?));
            props.0.retain(|p| p.id != 0x3701);
        }
        Ok(Attachment { props, embedded })
    }

    // ------------------------------------------------------------------------- the named properties

    fn read_names(&self) -> HashMap<u16, ([u8; 16], Name)> {
        let Ok(node) = self.top_node(0x61) else { return HashMap::new() };
        let Ok(props) = self.props_raw(&node, 1252) else { return HashMap::new() };
        let get = |id: u16| props.iter().find(|p| p.id == id).and_then(|p| if let Value::Bytes(b) = &p.value { Some(b.clone()) } else { None });
        match (get(0x0002), get(0x0003)) {
            (Some(guids), Some(entries)) => crate::msg_read::parse_names(&guids, &entries, &get(0x0004).unwrap_or_default()),
            _ => HashMap::new(),
        }
    }
}

fn inflate(bytes: &[u8], size: usize) -> Result<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, size.max(1) * 2).map_err(|_| bad("a compressed block can't be read"))
}

// ----------------------------------------------------------------------------- encoding

/// [MS-PST] 5.1: the permutation table (`mpbbCrypt`): encoding R, then S (for the cyclic
/// encoding), then I, R's inverse, which decodes.
const CRYPT: [u8; 768] = [
    65, 54, 19, 98, 168, 33, 110, 187, 244, 22, 204, 4, 127, 100, 232, 93, 30, 242, 203, 42, 116, 197, 94, 53, 210, 149, 71, 158, 150, 45, 154, 136,
    76, 125, 132, 63, 219, 172, 49, 182, 72, 95, 246, 196, 216, 57, 139, 231, 35, 59, 56, 142, 200, 193, 223, 37, 177, 32, 165, 70, 96, 78, 156, 251,
    170, 211, 86, 81, 69, 124, 85, 0, 7, 201, 43, 157, 133, 155, 9, 160, 143, 173, 179, 15, 99, 171, 137, 75, 215, 167, 21, 90, 113, 102, 66, 191, 38,
    74, 107, 152, 250, 234, 119, 83, 178, 112, 5, 44, 253, 89, 58, 134, 126, 206, 6, 235, 130, 120, 87, 199, 141, 67, 175, 180, 28, 212, 91, 205, 226,
    233, 39, 79, 195, 8, 114, 128, 207, 176, 239, 245, 40, 109, 190, 48, 77, 52, 146, 213, 14, 60, 34, 50, 229, 228, 249, 159, 194, 209, 10, 129, 18,
    225, 238, 145, 131, 118, 227, 151, 230, 97, 138, 23, 121, 164, 183, 220, 144, 122, 92, 140, 2, 166, 202, 105, 222, 80, 26, 17, 147, 185, 82, 135,
    88, 252, 237, 29, 55, 73, 27, 106, 224, 41, 51, 153, 189, 108, 217, 148, 243, 64, 84, 111, 240, 198, 115, 184, 214, 62, 101, 24, 68, 31, 221, 103,
    16, 241, 12, 25, 236, 174, 3, 161, 20, 123, 169, 11, 255, 248, 163, 192, 162, 1, 247, 46, 188, 36, 104, 117, 13, 254, 186, 47, 181, 208, 218, 61,
    20, 83, 15, 86, 179, 200, 122, 156, 235, 101, 72, 23, 22, 21, 159, 2, 204, 84, 124, 131, 0, 13, 12, 11, 162, 98, 168, 118, 219, 217, 237, 199, 197,
    164, 220, 172, 133, 116, 214, 208, 167, 155, 174, 154, 150, 113, 102, 195, 99, 153, 184, 221, 115, 146, 142, 132, 125, 165, 94, 209, 93, 147, 177,
    87, 81, 80, 128, 137, 82, 148, 79, 78, 10, 107, 188, 141, 127, 110, 71, 70, 65, 64, 68, 1, 17, 203, 3, 63, 247, 244, 225, 169, 143, 60, 58, 249,
    251, 240, 25, 48, 130, 9, 46, 201, 157, 160, 134, 73, 238, 111, 77, 109, 196, 45, 129, 52, 37, 135, 27, 136, 170, 252, 6, 161, 18, 56, 253, 76, 66,
    114, 100, 19, 55, 36, 106, 117, 119, 67, 255, 230, 180, 75, 54, 92, 228, 216, 53, 61, 69, 185, 44, 236, 183, 49, 43, 41, 7, 104, 163, 14, 105, 123,
    24, 158, 33, 57, 190, 40, 26, 91, 120, 245, 35, 202, 42, 176, 175, 62, 254, 4, 140, 231, 229, 152, 50, 149, 211, 246, 74, 232, 166, 234, 233, 243,
    213, 47, 112, 32, 242, 31, 5, 103, 173, 85, 16, 206, 205, 227, 39, 59, 218, 186, 215, 194, 38, 212, 145, 29, 210, 28, 34, 51, 248, 250, 241, 90,
    239, 207, 144, 182, 139, 181, 189, 192, 191, 8, 151, 30, 108, 226, 97, 224, 198, 193, 89, 171, 187, 88, 222, 95, 223, 96, 121, 126, 178, 138, 71,
    241, 180, 230, 11, 106, 114, 72, 133, 78, 158, 235, 226, 248, 148, 83, 224, 187, 160, 2, 232, 90, 9, 171, 219, 227, 186, 198, 124, 195, 16, 221,
    57, 5, 150, 48, 245, 55, 96, 130, 140, 201, 19, 74, 107, 29, 243, 251, 143, 38, 151, 202, 145, 23, 1, 196, 50, 45, 110, 49, 149, 255, 217, 35, 209,
    0, 94, 121, 220, 68, 59, 26, 40, 197, 97, 87, 32, 144, 61, 131, 185, 67, 190, 103, 210, 70, 66, 118, 192, 109, 91, 126, 178, 15, 22, 41, 60, 169,
    3, 84, 13, 218, 93, 223, 246, 183, 199, 98, 205, 141, 6, 211, 105, 92, 134, 214, 20, 247, 165, 102, 117, 172, 177, 233, 69, 33, 112, 12, 135, 159,
    116, 164, 34, 76, 111, 191, 31, 86, 170, 46, 179, 120, 51, 80, 176, 163, 146, 188, 207, 25, 28, 167, 99, 203, 30, 77, 62, 75, 27, 155, 79, 231, 240,
    238, 173, 58, 181, 89, 4, 234, 64, 85, 37, 81, 229, 122, 137, 56, 104, 82, 123, 252, 39, 174, 215, 189, 250, 7, 244, 204, 142, 95, 239, 53, 156,
    132, 43, 21, 213, 119, 52, 73, 182, 18, 10, 127, 113, 136, 253, 157, 24, 65, 125, 147, 216, 88, 44, 206, 254, 36, 175, 222, 184, 54, 200, 161, 128,
    166, 153, 152, 168, 47, 14, 129, 101, 115, 228, 194, 162, 138, 212, 225, 17, 208, 8, 139, 42, 242, 237, 154, 100, 63, 193, 108, 249, 236,
];

/// [MS-PST] 5.1, decoding ("compressible encryption", Outlook's default for .pst files).
fn permute(bytes: &mut [u8]) {
    for b in bytes {
        *b = CRYPT[512 + *b as usize];
    }
}

/// [MS-PST] 5.2 ("high encryption"): the same function encodes and decodes; the key is the
/// block id's low 32 bits.
fn cyclic(bytes: &mut [u8], key: u32) {
    let mut w = ((key ^ (key >> 16)) & 0xFFFF) as u16;
    for b in bytes {
        let mut v = *b;
        v = v.wrapping_add(w as u8);
        v = CRYPT[v as usize];
        v = v.wrapping_add((w >> 8) as u8);
        v = CRYPT[256 + v as usize];
        v = v.wrapping_sub((w >> 8) as u8);
        v = CRYPT[512 + v as usize];
        v = v.wrapping_sub(w as u8);
        *b = v;
        w = w.wrapping_add(1);
    }
}

// ----------------------------------------------------------------------------- heaps, tables

/// A node's data blocks (each a page of its heap) and its subnodes.
struct Node {
    blocks: Vec<Vec<u8>>,
    /// The 4 KB-page layout's wider heap ids.
    wide: bool,
    subs: HashMap<u32, (u64, u64)>,
}

impl Node {
    /// The heap's first block: (client signature, the user root's HID).
    fn heap_header(&self) -> Result<(u8, u32)> {
        let first = self.blocks.first().ok_or_else(|| bad("a list is empty"))?;
        if first.get(2) != Some(&0xEC) {
            return Err(bad("a heap is damaged"));
        }
        Ok((first[3], u32_at(first, 4).unwrap_or(0)))
    }

    /// An item of the heap by its HID: its type (5 bits, 0), its index in its block (11 bits; 14
    /// in the 4 KB-page files, whose heap blocks are 64 KB), then its block.
    fn heap(&self, hid: u32) -> Option<&[u8]> {
        if hid & 0x1F != 0 {
            return None;
        }
        let (index, block) = if self.wide { ((hid >> 5) & 0x3FFF, hid >> 19) } else { ((hid >> 5) & 0x7FF, hid >> 16) };
        let (index, block) = (index as usize, self.blocks.get(block as usize)?);
        let map = u16_at(block, 0)? as usize;
        let count = u16_at(block, map)? as usize;
        if index == 0 || index > count {
            return None;
        }
        let start = u16_at(block, map + 4 + 2 * (index - 1))? as usize;
        let end = u16_at(block, map + 4 + 2 * index)? as usize;
        block.get(start..end)
    }

    /// A B-tree on the heap: every (key, data) record, in order.
    fn bth(&self, hid: u32) -> Result<(usize, usize, Vec<(Vec<u8>, Vec<u8>)>)> {
        let header = self.heap(hid).ok_or_else(|| bad("a B-tree header is missing"))?;
        if header.first() != Some(&0xB5) || header.len() < 8 {
            return Err(bad("a B-tree header is damaged"));
        }
        let (key, data, levels) = (header[1] as usize, header[2] as usize, header[3]);
        let root = u32_at(header, 4).unwrap_or(0);
        let mut out = Vec::new();
        if root != 0 {
            self.bth_records(root, key, data, levels, &mut out)?;
        }
        Ok((key, data, out))
    }

    fn bth_records(&self, hid: u32, key: usize, data: usize, level: u8, out: &mut Vec<(Vec<u8>, Vec<u8>)>) -> Result<()> {
        let records = self.heap(hid).ok_or_else(|| bad("a B-tree page is missing"))?;
        if level == 0 {
            for r in records.chunks_exact(key + data).take(MAX_ITEMS) {
                out.push((r[..key].to_vec(), r[key..].to_vec()));
            }
        } else {
            for r in records.chunks_exact(key + 4).take(MAX_ITEMS) {
                self.bth_records(u32_at(r, key).unwrap_or(0), key, data, level - 1, out)?;
            }
        }
        Ok(())
    }

    /// The bytes an HNID names: a heap item, else a subnode's data (read through `pst`).
    fn hnid(&self, pst: &Pst, hnid: u32) -> Result<Vec<u8>> {
        if hnid == 0 {
            return Ok(Vec::new());
        }
        if hnid & 0x1F == 0 {
            return self.heap(hnid).map(<[u8]>::to_vec).ok_or_else(|| bad("a value is missing from its heap"));
        }
        let &(data, _) = self.subs.get(&hnid).ok_or_else(|| bad("a value's subnode is missing"))?;
        Ok(pst.blocks(data, 0)?.concat())
    }
}

impl Pst {
    /// A property context: every property, values decoded (8-bit text in `codepage`).
    fn props(&self, node: &Node, codepage: u32) -> Result<Props> {
        Ok(Props(self.props_raw(node, if codepage == 0 { 1252 } else { codepage })?))
    }

    fn props_raw(&self, node: &Node, codepage: u32) -> Result<Vec<Prop>> {
        let (client, root) = node.heap_header()?;
        if client != 0xBC {
            return Err(bad("a property list is damaged"));
        }
        let (_, _, records) = node.bth(root)?;
        let mut out = Vec::new();
        for (key, data) in records {
            let id = u16::from_le_bytes([key[0], key[1]]);
            let ptype = u16_at(&data, 0).unwrap_or(0);
            let raw = u32_at(&data, 2).unwrap_or(0);
            let Some(value) = self.value(node, ptype, raw, codepage)? else { continue };
            out.push(self.prop(id, ptype, value));
        }
        Ok(out)
    }

    /// A property's type and raw bytes (for an object value: its subnode id and size).
    fn raw_value(&self, node: &Node, want: u16) -> Result<Option<(u16, Vec<u8>)>> {
        let (_, root) = node.heap_header()?;
        let (_, _, records) = node.bth(root)?;
        for (key, data) in records {
            if u16::from_le_bytes([key[0], key[1]]) == want {
                let ptype = u16_at(&data, 0).unwrap_or(0);
                let raw = u32_at(&data, 2).unwrap_or(0);
                return Ok(Some((ptype, node.hnid(self, raw)?)));
            }
        }
        Ok(None)
    }

    fn prop(&self, id: u16, ptype: u16, value: Value) -> Prop {
        let named = if id >= 0x8000 { self.names.get(&id).cloned() } else { None };
        Prop { id, ptype, named, value }
    }

    /// A value: small ones are inside `raw`, the rest in the heap or a subnode it names.
    fn value(&self, node: &Node, ptype: u16, raw: u32, codepage: u32) -> Result<Option<Value>> {
        let inline = |raw: u32| -> Option<Value> {
            match ptype {
                0x0002 => Some(Value::Int(i64::from(raw as u16 as i16))),
                0x0003 | 0x000A => Some(Value::Int(i64::from(raw as i32))),
                0x0004 => Some(Value::Float(f64::from(f32::from_bits(raw)))),
                0x000B => Some(Value::Bool(raw & 0xFF != 0)),
                _ => None,
            }
        };
        if let Some(v) = inline(raw) {
            return Ok(Some(v));
        }
        let bytes = match node.hnid(self, raw) {
            Ok(b) => b,
            Err(_) => return Ok(None),
        };
        Ok(decode_value(ptype, &bytes, codepage))
    }

    /// A table context's rows: each row's properties, plus its row id as 0x67F2 (an attachment's
    /// subnode id in an attachment table).
    fn table_rows(&self, node: &Node, codepage: u32) -> Result<Vec<Props>> {
        let (client, root) = node.heap_header()?;
        if client != 0x7C {
            return Err(bad("a table is damaged"));
        }
        let info = node.heap(root).ok_or_else(|| bad("a table's header is missing"))?.to_vec();
        if info.len() < 22 {
            return Err(bad("a table's header is cut short"));
        }
        let columns = info[1] as usize;
        let row_size = u16_at(&info, 8).unwrap_or(0) as usize;
        let bitmap_at = u16_at(&info, 6).unwrap_or(0) as usize;
        let row_index = u32_at(&info, 10).unwrap_or(0);
        let rows_hnid = u32_at(&info, 14).unwrap_or(0);
        if row_size == 0 {
            return Ok(Vec::new());
        }
        let mut cols = Vec::new();
        for i in 0..columns {
            let at = 22 + i * 8;
            let Some(c) = info.get(at..at + 8) else { break };
            let tag = u32_at(c, 0).unwrap_or(0);
            cols.push(((tag >> 16) as u16, tag as u16, u16_at(c, 4).unwrap_or(0) as usize, c[6] as usize, c[7] as usize));
        }
        let count = if row_index == 0 { 0 } else { node.bth(row_index)?.2.len() };
        // the rows: one heap item, or a subnode's blocks (rows never cross a block)
        let pieces: Vec<Vec<u8>> = if rows_hnid == 0 {
            Vec::new()
        } else if rows_hnid & 0x1F == 0 {
            vec![node.heap(rows_hnid).map(<[u8]>::to_vec).unwrap_or_default()]
        } else {
            match node.subs.get(&rows_hnid) {
                Some(&(data, _)) => self.blocks(data, 0)?,
                None => Vec::new(),
            }
        };
        let mut out = Vec::new();
        'rows: for piece in &pieces {
            for row in piece.chunks_exact(row_size) {
                if out.len() >= count.min(MAX_ITEMS) {
                    break 'rows;
                }
                let mut props = vec![Prop { id: 0x67F2, ptype: 0x0003, named: None, value: Value::Int(i64::from(u32_at(row, 0).unwrap_or(0))) }];
                for &(id, ptype, offset, size, bit) in &cols {
                    let present = row.get(bitmap_at + bit / 8).is_some_and(|b| b & (0x80 >> (bit % 8)) != 0);
                    if !present || id == 0x67F2 {
                        continue;
                    }
                    let Some(cell) = row.get(offset..offset + size) else { continue };
                    let value = match size {
                        1 => decode_value(ptype, cell, codepage),
                        2 => decode_value(ptype, cell, codepage),
                        8 => decode_value(ptype, cell, codepage),
                        4 => match self.value(node, ptype, u32_at(cell, 0).unwrap_or(0), codepage)? {
                            Some(v) => Some(v),
                            None => continue,
                        },
                        _ => decode_value(ptype, cell, codepage),
                    };
                    if let Some(v) = value {
                        props.push(self.prop(id, ptype, v));
                    }
                }
                out.push(Props(props));
            }
        }
        Ok(out)
    }

    /// The row ids of a table (the B-tree of its row index): the nodes a hierarchy or contents
    /// table lists.
    fn row_ids(&self, node: &Node) -> Result<Vec<u32>> {
        let (client, root) = node.heap_header()?;
        if client != 0x7C {
            return Err(bad("a table is damaged"));
        }
        let info = node.heap(root).ok_or_else(|| bad("a table's header is missing"))?;
        let row_index = u32_at(info, 10).unwrap_or(0);
        if row_index == 0 {
            return Ok(Vec::new());
        }
        let (_, _, records) = node.bth(row_index)?;
        // in the order of the rows (the row index's values), as Outlook lists them
        let mut rows: Vec<(u32, u32)> = records
            .iter()
            .map(|(k, d)| (u32_at(k, 0).unwrap_or(0), if d.len() >= 4 { u32_at(d, 0).unwrap_or(0) } else { u32::from(u16_at(d, 0).unwrap_or(0)) }))
            .collect();
        rows.sort_by_key(|&(_, at)| at);
        Ok(rows.into_iter().map(|(id, _)| id).collect())
    }
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
}

/// A value's bytes as a value of `ptype`.
fn decode_value(ptype: u16, b: &[u8], codepage: u32) -> Option<Value> {
    let fixed = |size: usize, i: usize| b.get(i * size..(i + 1) * size);
    let one = |ptype: u16, c: &[u8]| -> Option<Value> {
        Some(match ptype {
            0x0002 => Value::Int(i64::from(i16::from_le_bytes(c.get(..2)?.try_into().ok()?))),
            0x0003 | 0x000A => Value::Int(i64::from(i32::from_le_bytes(c.get(..4)?.try_into().ok()?))),
            0x0004 => Value::Float(f64::from(f32::from_le_bytes(c.get(..4)?.try_into().ok()?))),
            0x0005 | 0x0007 => Value::Float(f64::from_le_bytes(c.get(..8)?.try_into().ok()?)),
            0x0006 | 0x0014 => Value::Int(i64::from_le_bytes(c.get(..8)?.try_into().ok()?)),
            0x000B => Value::Bool(*c.first()? != 0),
            0x0040 => Value::Time(i64::from_le_bytes(c.get(..8)?.try_into().ok()?)),
            0x0048 => Value::Guid(c.get(..16)?.try_into().ok()?),
            0x001F => Value::Text(utf16(c)),
            0x001E => Value::Text(crate::fts::decode(c, codepage)),
            0x0102 => Value::Bytes(c.to_vec()),
            _ => return None,
        })
    };
    match ptype {
        0x1002 | 0x1003 | 0x1004 | 0x1005 | 0x1006 | 0x1007 | 0x1014 | 0x1040 | 0x1048 => {
            let size = match ptype {
                0x1002 => 2,
                0x1003 | 0x1004 => 4,
                0x1048 => 16,
                _ => 8,
            };
            Some(Value::Multi((0..(b.len() / size).min(MAX_ITEMS)).filter_map(|i| one(ptype & 0x0FFF, fixed(size, i)?)).collect()))
        }
        0x101E | 0x101F | 0x1102 => {
            // a count, then each value's offset
            let count = (u32_at(b, 0)? as usize).min(MAX_ITEMS).min(b.len() / 4);
            let offsets: Vec<usize> = (0..count).filter_map(|i| u32_at(b, 4 + 4 * i).map(|o| o as usize)).collect();
            Some(Value::Multi(
                (0..offsets.len())
                    .filter_map(|i| {
                        let end = offsets.get(i + 1).copied().unwrap_or(b.len());
                        one(ptype & 0x0FFF, b.get(offsets[i]..end)?)
                    })
                    .collect(),
            ))
        }
        // (an object: a message inside, read with its attachment)
        0x000D => None,
        _ => one(ptype, b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_permutation_decodes_what_it_encodes() {
        for x in 0..=255u8 {
            assert_eq!(CRYPT[512 + CRYPT[x as usize] as usize], x);
        }
        let mut seen = [false; 256];
        for x in &CRYPT[..256] {
            seen[*x as usize] = true;
        }
        assert!(seen.iter().all(|s| *s), "R is a permutation");
    }

    #[test]
    fn the_cyclic_encoding_undoes_itself() {
        let text = b"Subject: hello from a .pst file".to_vec();
        let mut b = text.clone();
        cyclic(&mut b, 0x1234_5678);
        assert_ne!(b, text);
        cyclic(&mut b, 0x1234_5678);
        assert_eq!(b, text);
    }

    /// Reads a real .pst or .ost (read only), e.g.
    /// `ELEONORA_PST=C:\path\file.ost cargo test -p eleonora-core --lib pst::tests::real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real() {
        let Ok(path) = std::env::var("ELEONORA_PST") else { return };
        let pst = Pst::open(Path::new(&path)).unwrap();
        let folders = pst.folders().unwrap();
        let mut done = 0;
        let mut failed = 0;
        for f in &folders {
            println!("{} [{}] {} items, {} unread", f.path, f.class, f.items, f.unread);
            if !f.is_mail() {
                continue;
            }
            for nid in pst.messages(f.nid).unwrap().into_iter().take(20) {
                match pst.message_mime(nid) {
                    Ok(mime) => {
                        let parsed = crate::parse::parse(&mime, Default::default(), chrono::Utc::now().timestamp());
                        if done < 3 {
                            println!("  {} bytes, {} attachments, date {}", mime.len(), parsed.attachments.len(), parsed.date);
                        }
                        done += 1;
                    }
                    Err(e) => {
                        failed += 1;
                        println!("  {nid:#x}: {e}");
                    }
                }
            }
        }
        println!("{} folders, {done} messages read, {failed} failed", folders.len());
        assert_eq!(failed, 0);
    }
}
