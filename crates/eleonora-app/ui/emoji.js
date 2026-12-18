// Emoji by name, for typing ":" and a name while writing (Pandora's emoji suggestions). Names
// are the common short codes (as Slack, GitHub, and Gmail use them) and the words people look
// for; the list is kept small on purpose: the everyday ones.
"use strict";

const EMOJI = [
  ["smile", "😄", "happy"], ["grin", "😁", ""], ["laughing", "😆", "lol"], ["joy", "😂", "tears of joy"], ["rofl", "🤣", "rolling"],
  ["slightly_smiling", "🙂", "smiley"], ["wink", "😉", ""], ["blush", "😊", ""], ["innocent", "😇", "angel"], ["heart_eyes", "😍", "love"],
  ["star_struck", "🤩", ""], ["kiss", "😘", ""], ["yum", "😋", ""], ["stuck_out_tongue", "😛", "tongue"], ["thinking", "🤔", "hmm"],
  ["neutral", "😐", ""], ["expressionless", "😑", ""], ["unamused", "😒", ""], ["roll_eyes", "🙄", "eye roll"], ["grimacing", "😬", ""],
  ["relieved", "😌", ""], ["pensive", "😔", ""], ["sleepy", "😪", ""], ["sleeping", "😴", "zzz"], ["mask", "😷", "sick"],
  ["nauseated", "🤢", ""], ["hot", "🥵", ""], ["cold", "🥶", ""], ["dizzy_face", "😵", ""], ["exploding_head", "🤯", "mind blown"],
  ["cowboy", "🤠", ""], ["partying", "🥳", "party"], ["sunglasses", "😎", "cool"], ["nerd", "🤓", ""], ["confused", "😕", ""],
  ["worried", "😟", ""], ["frowning", "☹️", "sad"], ["open_mouth", "😮", "wow"], ["astonished", "😲", "surprised"], ["flushed", "😳", "embarrassed"],
  ["pleading", "🥺", ""], ["cry", "😢", ""], ["sob", "😭", ""], ["scream", "😱", ""], ["sweat_smile", "😅", ""],
  ["angry", "😠", ""], ["rage", "😡", ""], ["skull", "💀", ""], ["poop", "💩", ""], ["clown", "🤡", ""],
  ["thumbsup", "👍", "+1 like yes"], ["thumbsdown", "👎", "-1 no"], ["ok_hand", "👌", "okay"], ["clap", "👏", "applause"], ["wave", "👋", "hello bye"],
  ["raised_hands", "🙌", "hooray"], ["pray", "🙏", "thanks please"], ["handshake", "🤝", "deal"], ["muscle", "💪", "strong"], ["point_up", "☝️", ""],
  ["point_right", "👉", ""], ["point_left", "👈", ""], ["point_down", "👇", ""], ["v", "✌️", "peace victory"], ["crossed_fingers", "🤞", "luck"],
  ["writing_hand", "✍️", ""], ["eyes", "👀", "look"], ["brain", "🧠", ""], ["heart", "❤️", "love red"], ["orange_heart", "🧡", ""],
  ["yellow_heart", "💛", ""], ["green_heart", "💚", ""], ["blue_heart", "💙", ""], ["purple_heart", "💜", ""], ["black_heart", "🖤", ""],
  ["broken_heart", "💔", ""], ["sparkling_heart", "💖", ""], ["sparkles", "✨", ""], ["star", "⭐", ""], ["fire", "🔥", "lit"],
  ["100", "💯", "hundred"], ["boom", "💥", ""], ["zap", "⚡", "lightning"], ["tada", "🎉", "congratulations celebrate"], ["confetti", "🎊", ""],
  ["balloon", "🎈", ""], ["gift", "🎁", "present"], ["birthday", "🎂", "cake"], ["trophy", "🏆", "win"], ["medal", "🏅", ""],
  ["check", "✅", "done yes"], ["x", "❌", "no wrong"], ["warning", "⚠️", "caution"], ["no_entry", "⛔", "stop"], ["question", "❓", ""],
  ["exclamation", "❗", ""], ["bulb", "💡", "idea"], ["mag", "🔍", "search"], ["lock", "🔒", "secure"], ["key", "🔑", "password"],
  ["bell", "🔔", ""], ["pushpin", "📌", "pin"], ["paperclip", "📎", "attachment"], ["memo", "📝", "note"], ["pencil", "✏️", ""],
  ["calendar", "📅", "date"], ["clock", "🕒", "time"], ["hourglass", "⏳", "wait"], ["alarm", "⏰", ""], ["email", "📧", "mail"],
  ["envelope", "✉️", "letter"], ["inbox", "📥", ""], ["outbox", "📤", ""], ["package", "📦", "box shipping"], ["phone", "📞", "call"],
  ["iphone", "📱", "mobile"], ["computer", "💻", "laptop"], ["desktop", "🖥️", ""], ["printer", "🖨️", ""], ["chart", "📈", "graph up"],
  ["chart_down", "📉", ""], ["bar_chart", "📊", ""], ["clipboard", "📋", ""], ["folder", "📁", ""], ["books", "📚", ""],
  ["money", "💰", "bag"], ["dollar", "💵", "cash"], ["credit_card", "💳", ""], ["receipt", "🧾", ""], ["briefcase", "💼", "work"],
  ["coffee", "☕", ""], ["tea", "🍵", ""], ["beer", "🍺", ""], ["beers", "🍻", "cheers"], ["wine", "🍷", ""],
  ["champagne", "🍾", ""], ["pizza", "🍕", ""], ["hamburger", "🍔", ""], ["taco", "🌮", ""], ["cookie", "🍪", ""],
  ["apple", "🍎", ""], ["sun", "☀️", "sunny"], ["cloud", "☁️", ""], ["rain", "🌧️", ""], ["umbrella", "☔", ""],
  ["snowflake", "❄️", "snow"], ["snowman", "⛄", ""], ["rainbow", "🌈", ""], ["moon", "🌙", "night"], ["earth", "🌍", "world globe"],
  ["rose", "🌹", "flower"], ["sunflower", "🌻", ""], ["tree", "🌳", ""], ["christmas_tree", "🎄", ""], ["jack_o_lantern", "🎃", "halloween"],
  ["dog", "🐶", ""], ["cat", "🐱", ""], ["bird", "🐦", "falcon"], ["eagle", "🦅", ""], ["fish", "🐟", ""],
  ["horse", "🐴", ""], ["unicorn", "🦄", ""], ["bee", "🐝", ""], ["butterfly", "🦋", ""], ["turtle", "🐢", ""],
  ["car", "🚗", ""], ["taxi", "🚕", ""], ["bus", "🚌", ""], ["train", "🚆", ""], ["airplane", "✈️", "flight plane"],
  ["rocket", "🚀", "launch"], ["ship", "🚢", ""], ["bike", "🚲", "bicycle"], ["house", "🏠", "home"], ["office", "🏢", "building"],
  ["hospital", "🏥", ""], ["school", "🏫", ""], ["flag", "🏁", "finish"], ["us", "🇺🇸", "usa america"], ["it", "🇮🇹", "italy"],
  ["soccer", "⚽", "football"], ["football", "🏈", ""], ["basketball", "🏀", ""], ["baseball", "⚾", ""], ["golf", "⛳", ""],
  ["music", "🎵", "note"], ["guitar", "🎸", ""], ["camera", "📷", "photo"], ["movie", "🎬", "film"], ["tv", "📺", ""],
  ["hammer", "🔨", "tools"], ["wrench", "🔧", "fix"], ["gear", "⚙️", "settings"], ["link", "🔗", ""], ["shield", "🛡️", "security"],
  ["construction", "🚧", "work in progress"], ["recycle", "♻️", ""], ["plus", "➕", ""], ["minus", "➖", ""], ["arrow_right", "➡️", ""],
  ["arrow_left", "⬅️", ""], ["arrow_up", "⬆️", ""], ["arrow_down", "⬇️", ""], ["repeat", "🔁", ""], ["new", "🆕", ""],
  ["free", "🆓", ""], ["sos", "🆘", "help"], ["ok", "🆗", ""], ["cool_button", "🆒", ""], ["speech", "💬", "chat comment"],
];

/** Emoji whose name, or one of its words, starts with `typed` (best first), at most `limit`. */
function emojiFor(typed, limit = 8) {
  const t = typed.toLowerCase();
  const starts = [], inside = [];
  for (const [name, char, words] of EMOJI) {
    if (name.startsWith(t)) starts.push([name, char]);
    else if (name.includes(t) || words.split(" ").some((w) => w.startsWith(t))) inside.push([name, char]);
  }
  return [...starts, ...inside].slice(0, limit);
}
