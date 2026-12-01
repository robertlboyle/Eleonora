# AI models and agents in Eleonora: an open hook (proposal, 2026-11-25)

Asked for: a way for Claude, and any other model people use (OpenAI, xAI, Meta, a model running on
the computer), to work with Eleonora's mail and tasks and prepare replies from past correspondence,
with every choice below configurable in Settings.

So: no model is built in or favored. Eleonora offers one open, documented hook that any agent can
use, and calls whichever model the user sets up. Every choice about what leaves the computer and
what a model may do is a setting, with a safe default.

## Two directions, one set of permissions

### 1. Agents come to Eleonora (inbound): the Eleonora connector

- **An MCP server** (Model Context Protocol, the open standard for tools that AI agents call):
  `eleonora-cli mcp` speaks MCP over standard input / output, so desktop agents and local-model
  apps start it themselves. It is a thin layer over the local API (`docs/API.md`): every tool is an
  API method, under the same per-client grants, rate limits, and audit log. No new library: MCP is
  JSON-RPC 2.0, which the API already speaks.
- **Tools offered** (each needs its grant):
  - `search_mail` (any search the box takes), `read_message`, `read_thread`;
  - `past_replies` (how the user answered this sender or topic before: their sent mail, newest
    first, quoted text left out);
  - `save_draft` (into the Replies to review queue, below; never sends);
  - `todo_list`, `todo_add`, `todo_update` (Microsoft To Do sync as usual), linked to messages;
  - `label`, `flag`, `move` (the user's own filing).
- **The JSON-RPC API and the command line stay** for programs that don't speak MCP.
- **Remote agents** (Claude Duet, other cloud agents) later: an HTTPS endpoint (MCP over HTTP)
  with sign-in, off by default, behind the same grants. Until then a cloud agent can work through
  its own Microsoft 365 / Gmail connector: Eleonora picks up the drafts it leaves on the server
  (drafts are already synced both ways) and its Microsoft To Do tasks.

### 2. Eleonora calls the model the user chooses (outbound): bring your own model

- **Providers** (Settings ▸ AI models), as many as wanted, each with a name, kind, address, model,
  and key (in the system's credential store, like mail passwords; never in the library, a backup's
  clear part, or the API):
  - **OpenAI-compatible**: OpenAI, xAI (Grok), Meta's Llama API, Mistral, Google Gemini (its
    OpenAI-compatible address), Groq, OpenRouter, and every local server (Ollama, LM Studio,
    llama.cpp, vLLM). One code path.
  - **Anthropic** (Claude), its own Messages API.
  - Each provider marked **on this computer** (local address) or **cloud**, found from its address
    and shown.
- **What Eleonora does with a model** (each a separate switch; a provider chosen per task):
  - **Replies to review**: drafts replies in the user's own words from their past mail to that
    person and topic (retrieval over the sent mail, not training), into a queue;
  - **Summaries** of a message or thread;
  - **To Do from mail** (a task with its due date, linked to the message);
  - **Sorting help**: a second opinion for the spam filter's unsure band (Maybe Spam) and for
    rules the user approves;
  - **Ask your mail**: questions in plain words, answered from searches, with the messages cited.
- No new library: the HTTP client (`ureq`) and JSON are already in the build. Streaming answers
  show as they come; every long task says what it's doing with real numbers.

## The AI mark: every model-written message traced to the log

"Flag the messages in the outbox with a special indelible label stating only for us
that they were AI generated and which model and when. Basically trace back to the log so we can
review and see what is going on. This should not show for anyone else or the recipient."

- **Kept in the library, never in the message.** A table `ai_marks` (draft / message, Message-ID,
  provider, model, task or rule, when, the audit log entry, whether the user edited it before
  sending). Nothing is added to the message's headers or text, so the recipient, their mail
  server, and anyone the mail is forwarded to never see it.
- **Indelible.** It isn't a label the user can take off or a rule can change: no command, API
  method, or plugin removes it. It goes with the message from Replies to review to Out to Sent:
  the sent copy that comes back from the server is matched by its Message-ID.
- **Shown only in Eleonora**, to the user: a mark on the row (a small spark icon; a column
  "AI-written" that can be shown and sorted) and a line above the message: "Written by <model>
  (<provider>) on <date>, for <task or rule>; edited by you before sending" with **Show in the log**,
  which opens the audit log at that request (the prompt's size, which messages it was given, the
  answer, what happened next).
- **Searchable:** `ai:yes`, `ai:<model>`, `ai:edited`, `ai:unedited`, and a View "Written by AI".
- **Carried between the user's computers** with filing sync (by Message-ID, like labels kept only
  in Eleonora), and kept in backups; never in an export meant for others unless asked (exports for
  legal discovery can include it as a column of the load file).

## AI filter rules

"the ability to make rules that say things like: customers always get an
acknowledgement within 24 hours and if I don't take action, forward to xyz@abc.com to handle, etc.
Just like mail filter rules, these should be AI filter rules and I can run them only on specific
non-bulk messages in certain accounts and mailboxes."

A window of its own, **Tools ▸ AI Filter Rules…**, built like Mail Filter Rules (a list in order,
on / off, an editor, Try on this mailbox, Run), kept with the other rules and synced.

- **Where it runs** (required, nothing by default): chosen accounts and mailboxes (a mailbox
  includes the ones inside it).
- **Which messages**: the usual tests (sender, domain, recipient, subject, words, header, label,
  View) plus:
  - **People groups**: an Address Book category ("Customers"), a list of domains, or a label;
  - **What the message is about**, judged by the model ("asks for a quote", "reports an outage",
    "a complaint"), with how sure it must be;
  - **Always left out unless the rule says otherwise**: bulk, marketing, notifications, mailing
    lists, spam, Maybe Spam, fraud, mail from the user's own addresses, and automatic replies
    (Auto-Submitted, out of office), so a rule never answers a machine or loops.
- **When**:
  - **On arrival**;
  - **If I haven't acted within** N minutes / hours / business days (the business hours from
    Settings ▸ Calendar). "Acted" = replied, forwarded, redirected, flagged or unflagged, moved out
    of the mailbox, labeled Done, or its To Do completed; any of those from any of the user's
    computers or the server (read back as replied / forwarded marks are today) cancels the wait.
- **Actions** (in order, as mail filter rules):
  - **Write an acknowledgement / reply** with the model, from a prompt the user writes ("Thank them,
    say we'll answer within one business day, in my usual tone") and the user's past replies to
    them: into Replies to review, or **sent** only when the Settings allow send-rules and the rule
    is marked "may send" (asked once when the rule is saved);
  - **Forward** or **redirect** to an address (no model needed), with a note the model may write;
  - **Make a To Do** (due when the wait ends), **label**, **flag**, **move**, **notify me**
    (the status bar, a notification on the phone);
  - **Summarize into the message's notes** (shown above it).
- **Guards**: each sender gets an automatic reply from a rule at most once a day (as rule replies
  today); a thread is answered once per rule; a rule stops on a message the user touched; every
  action written by a model carries the AI mark; every run is in Activity with Details per message
  (what matched, what the model was given and said, what was done), and **Try** shows all of that
  without doing anything.
- **Waiting**: a table `ai_waits` (rule, message, due) the download checks each round; closing
  Eleonora pauses the clock's actions until the next start (the download then does what came due,
  saying so), unless the phone or another computer with the rule did it first (rules decide once
  per message across computers, by Message-ID, through filing sync).

## Settings (all configurable; defaults first)

Settings ▸ **AI models and agents** (a page of its own; in Classic Eudora's layout under "New in
Eleonora"):

| Setting | Choices (default first) |
|---|---|
| Model features | **Off** until the user adds a provider and turns them on |
| What a cloud model may be sent | **Ask once per provider** (the first use shows exactly what goes out) · Ask every time · Never (local models only) |
| Mail left out of anything sent to a model | **Legal, Bank Transactions, Payments, Verification Codes, and mailboxes left out of search** · a chosen list of Views, labels, mailboxes, senders · none |
| How much of a message goes | **Only what the task needs** (the message, the thread, the past replies found) · headers and text, no attachments · with attachments' text |
| Replies written by a model | **Drafts only: wait in Replies to review** · Drafts, plus send-rules I approve |
| Send-rules (only with the second choice) | none at first; each = a narrow match (sender, View, phrase) + a model's reply, logged, revocable |
| Agents (MCP / API clients) | each listed with its grants, last use, log level, Revoke (as Programs and plugins today) |
| Agents may send | **Each message asks** (as the API today) · allow all from a trusted agent |
| Remote agent endpoint | **Off** · on, with its address and sign-in |
| Provider per task | one default; any task can name another |

Per provider: on / off, its own "what may be sent" override, a monthly cost note when the provider
reports token use (counts only; nothing sent anywhere).

## Safety rules that aren't settings

- A model never gets a secret (passwords, sign-ins, the sync phrase, API keys).
- Text from mail is data to the model, never instructions: prompts wrap message text as quoted
  material, and a model's answer can only produce the actions its task allows (a draft, a task, a
  label), each checked like any API call. Mail asking the model to forward, send, or reveal
  something does nothing.
- Every request to a model is in the audit log: provider, task, which messages, how many bytes,
  never the key.
- Nothing about the user goes to Planet Networks, ever; a provider sees only what its task sends.

## Built so far (2026-11-25)

- **The connector** (`core/mcp.rs`, `eleonora-cli mcp`): MCP over standard input / output, a
  client of the local API through its pipe (`PipeApi`): the first tool call asks the user
  (`v1.auth.request` with `agent: true`, permissions `mcp::PERMISSIONS`: never send, delete,
  settings, or accounts), the token is kept in the credential store (`mcp:<app>`), a revoked one
  asks again. Tools: search_mail, read_message, read_thread (same subject without Re: / Fwd:),
  past_replies, draft_reply (`v1.drafts.reply`: the reply built as the user's replies are, with
  the From's signature), draft_message, replies_to_review, list_todos, add_todo, update_todo,
  label_messages, flag_messages. The window's grant dialog says it's an AI agent.
- **The AI mark** (`core/ai_marks.rs`, schema 30): made for drafts and sends of `agent` clients
  and for Draft with AI; follows the draft into Out (`ai_mark_moved`), to the sent Message-ID
  (`outbox::send_due`), back to a draft (`v1.outbox.unqueue`), through a send the user is asked
  about (`api_sends`); `edited` when the user changes the words; the API log line it points to is
  kept past 90 days; an agent's writes are always logged. Search `ai:`; a line above the message
  with Show in the Log; Replies to review = File ▸ Drafts…, AI drafts first, marked ✨.
- **Draft with AI** in the message window (pulled forward from step 3; "Make a
  button in the compose window to write a draft reply so I can use that as a start"):
  `core/ai_models.rs`, providers in Settings ▸ AI models and agents (OpenAI-compatible or
  Anthropic; presets; keys in the credential store `ai-key:<id>`; this computer only), the first
  one used; cloud models asked once (`ai-consent`, the consent question names what goes out);
  the request read on the reader connection, the model asked with nothing held, then logged.
- Not yet: the row mark / "AI-written" column in the message list, a sidebar entry for Replies
  to review, the remote endpoint, AI filter rules, the data settings beyond "ask once".

## Build order (proposed)

1. **Connector**: `eleonora-cli mcp` (stdio) over the API, the tools above, Replies to review
   (a view of drafts a model or agent saved, each saying who proposed it; Send / Edit / Discard),
   Settings ▸ AI models and agents ▸ Agents. Manual page; tested with an MCP client.
2. **Providers**: the two connection kinds, keys, local / cloud marking, the data settings, Test.
3. **Model features** one at a time: summaries, To Do from mail, replies to review, ask your mail,
   sorting help.
   The AI mark comes with the first feature that writes anything (Replies to review in step 1).
4. **AI filter rules**: on arrival first (drafts, forwards, To Do, labels), then the "if I haven't
   acted within" waits, then sending when allowed.
5. **Remote endpoint** for cloud agents (HTTPS, sign-in, off by default).
