//! The words routing instructions are made of, in English and Indonesian. Phrases are
//! lowercase words separated by one space; a list is tried in order, so a longer phrase
//! comes before a shorter one it starts with.

/// Words that may come before an instruction without changing it.
pub(super) const FILLERS: &[&str] = &[
    "please", "pls", "plz", "kindly", "and", "but", "then", "so", "also", "just", "now", "ok", "okay", "hey", "actually", "instead",
    "rather", "tolong", "dan", "tapi", "terus", "lalu", "trus", "jadi", "nah", "oke", "sekarang", "langsung", "yuk", "ayo", "dong",
    "sih", "deh", "aja", "saja",
];

/// Words that make a question a polite request ("can you use codex?").
pub(super) const POLITE: &[&str] = &["can", "could", "would", "will", "you", "bisa", "bisakah", "tolong", "mau", "maukah", "please", "pls"];

/// Phrases before an instruction that say how long it holds or that it is the only choice.
pub(super) const LEADS: &[(&str, Lead)] = &[
    ("from now on", Lead::Lasting),
    ("from here on out", Lead::Lasting),
    ("from here on", Lead::Lasting),
    ("going forward", Lead::Lasting),
    ("for the rest of the session", Lead::Lasting),
    ("for the rest of this session", Lead::Lasting),
    ("for this session", Lead::Lasting),
    ("until i say otherwise", Lead::Lasting),
    ("henceforth", Lead::Lasting),
    ("always", Lead::Lasting),
    ("mulai sekarang dan seterusnya", Lead::Lasting),
    ("mulai sekarang", Lead::Lasting),
    ("mulai dari sekarang", Lead::Lasting),
    ("untuk seterusnya", Lead::Lasting),
    ("seterusnya", Lead::Lasting),
    ("untuk sesi ini", Lead::Lasting),
    ("selamanya", Lead::Lasting),
    ("selalu", Lead::Lasting),
    ("i want to", Lead::Once),
    ("i want", Lead::Once),
    ("i'd like to", Lead::Once),
    ("i'd like", Lead::Once),
    ("i'd rather", Lead::Once),
    ("i'd prefer", Lead::Once),
    ("i prefer", Lead::Once),
    ("let's", Lead::Once),
    ("lets", Lead::Once),
    ("saya mau", Lead::Once),
    ("aku mau", Lead::Once),
    ("saya ingin", Lead::Once),
    ("aku ingin", Lead::Once),
    ("aku pengen", Lead::Once),
    ("pengen", Lead::Once),
    ("this time", Lead::Once),
    ("for this one", Lead::Once),
    ("for this", Lead::Once),
    ("for now", Lead::Once),
    ("kali ini", Lead::Once),
    ("untuk ini", Lead::Once),
    ("only", Lead::Only),
    ("hanya", Lead::Only),
    ("cuma", Lead::Only),
    ("cuman", Lead::Only),
];

/// What a lead phrase says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lead {
    /// For the rest of the session.
    Lasting,
    /// For this turn, as any instruction without a lead.
    Once,
    /// This target and nothing else.
    Only,
}

/// Phrases that say this holds for the session wherever they stand in the sentence.
pub(super) const LASTING_MARKS: &[&str] = &[
    "from now on",
    "going forward",
    "from here on",
    "for the rest of the session",
    "for the rest of this session",
    "until i say otherwise",
    "until further notice",
    "mulai sekarang",
    "seterusnya",
    "untuk sesi ini",
];

/// What a phrase after the target says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Closing {
    /// It holds for the rest of the session ("from now on", "terus").
    pub(super) lasting: bool,
    /// It holds for the session when it rules something out ("anymore", "lagi").
    pub(super) lasting_if_avoided: bool,
    /// This target and nothing else ("only", "doang").
    pub(super) only: bool,
    /// It points at this turn ("for this", "this time").
    pub(super) pointed: bool,
    /// Something that only an instruction ends with ("please", "aja").
    pub(super) signal: bool,
}

const SIGNAL: Closing = Closing { lasting: false, lasting_if_avoided: false, only: false, pointed: false, signal: true };
const POINTED: Closing = Closing { pointed: true, ..SIGNAL };
const LASTING: Closing = Closing { lasting: true, ..SIGNAL };
const ANYMORE: Closing = Closing { lasting_if_avoided: true, ..SIGNAL };
const ONLY: Closing = Closing { only: true, ..SIGNAL };

/// Phrases an instruction may end with, and what each says. The second value is `true`
/// for a word that has this meaning only as the last word of the clause ("terus" is also
/// "then").
pub(super) const CLOSINGS: &[(&str, Closing, bool)] = &[
    ("for the rest of the session", LASTING, false),
    ("for the rest of this session", LASTING, false),
    ("for the whole session", LASTING, false),
    ("for this session", LASTING, false),
    ("for the session", LASTING, false),
    ("this session", LASTING, false),
    ("from now on", LASTING, false),
    ("from here on out", LASTING, false),
    ("from here on", LASTING, false),
    ("going forward", LASTING, false),
    ("until i say otherwise", LASTING, false),
    ("until further notice", LASTING, false),
    ("mulai sekarang", LASTING, false),
    ("untuk seterusnya", LASTING, false),
    ("seterusnya", LASTING, false),
    ("untuk sesi ini", LASTING, false),
    ("di sesi ini", LASTING, false),
    ("selamanya", LASTING, false),
    ("always", LASTING, true),
    ("selalu", LASTING, true),
    ("terus", LASTING, true),
    ("anymore", ANYMORE, false),
    ("any more", ANYMORE, false),
    ("again", ANYMORE, true),
    ("lagi", ANYMORE, true),
    ("for this one", POINTED, false),
    ("for this task", POINTED, false),
    ("for this turn", POINTED, false),
    ("for this question", POINTED, false),
    ("for this", POINTED, false),
    ("for that", POINTED, false),
    ("for it", POINTED, false),
    ("on this", POINTED, false),
    ("this time", POINTED, false),
    ("for now", POINTED, false),
    ("kali ini", POINTED, false),
    ("untuk ini", POINTED, false),
    ("buat ini", POINTED, false),
    ("yang ini", POINTED, false),
    ("dulu", POINTED, false),
    ("only", ONLY, false),
    ("doang", ONLY, false),
    ("please", SIGNAL, false),
    ("pls", SIGNAL, false),
    ("plz", SIGNAL, false),
    ("instead", SIGNAL, false),
    ("rather", SIGNAL, false),
    ("now", SIGNAL, false),
    ("here", SIGNAL, false),
    ("thanks", SIGNAL, false),
    ("thx", SIGNAL, false),
    ("aja", SIGNAL, false),
    ("saja", SIGNAL, false),
    ("dong", SIGNAL, false),
    ("ya", SIGNAL, false),
    ("yah", SIGNAL, false),
    ("deh", SIGNAL, false),
    ("sih", SIGNAL, false),
    ("nih", SIGNAL, false),
    ("sekarang", SIGNAL, false),
    ("lah", SIGNAL, false),
    ("ok", SIGNAL, false),
    ("okay", SIGNAL, false),
];

/// Words after which a new clause may start.
pub(super) const JOINERS: &[&str] = &[",", "and", "but", "then", "please", "pls", "dan", "tapi", "terus", "lalu", "trus", "tolong", "kemudian"];

/// Words that may follow a target and leave the phrase an instruction about routing: the
/// rest of the sentence says what to do with it.
pub(super) const GO_ON: &[&str] = &[
    ",", "to", "and", "but", "then", "so", "for", "dan", "tapi", "terus", "lalu", "untuk", "buat", "agar", "supaya", "biar", "trus",
];

/// A sentence starting with one of these asks about something, so how it ends is no order.
pub(super) const QUESTIONS: &[&str] = &[
    "what", "why", "how", "is", "are", "does", "do", "did", "which", "who", "where", "when", "apa", "apakah", "kenapa", "mengapa",
    "bagaimana", "gimana", "kok", "siapa", "kapan", "dimana", "mana", "berapa",
];

/// Words that make a closing `with opus` part of the work ("replace sonnet with opus") or
/// deny it ("never answer with opus").
pub(super) const NOT_AN_ORDER: &[&str] = &[
    "don't", "dont", "not", "never", "replace", "swap", "rename", "compare", "change", "update", "migrate", "jangan", "ganti", "tukar",
    "bandingkan", "ubah", "migrasi", "bukan",
];

/// Words before a closing `using` or `pakai` that make it a description ("we are using codex").
pub(super) const DESCRIBING: &[&str] = &[
    "i", "i'm", "im", "am", "are", "is", "we", "we're", "they", "was", "were", "been", "started", "keep", "by", "when", "after",
    "before", "saya", "aku", "kami", "kita", "mereka", "dia", "lagi", "sedang", "sudah", "udah", "masih", "juga", "yang", "waktu",
    "saat", "ketika", "pas", "sambil", "biasanya", "selalu", "pernah", "sering", "kalau", "kalo", "jika", "still", "always", "usually",
    "often", "also",
];

/// Words a describing clause starts with ("it fails with opus", "ini jalan pakai codex").
pub(super) const SUBJECTS: &[&str] = &[
    "it", "it's", "its", "this", "that", "the", "a", "an", "i", "i'm", "we", "they", "he", "she", "my", "our", "your", "their", "there",
    "everything", "something", "nothing", "which", "ini", "itu", "aku", "saya", "kami", "kita", "mereka", "dia", "yang",
];

/// Verbs that ask for a target at the start of a clause; a target follows.
pub(super) const WANT_VERBS: &[(&str, bool)] = &[
    ("route this to", false),
    ("route it to", false),
    ("route that to", false),
    ("route to", false),
    ("reroute to", false),
    ("switch over to", false),
    ("switch back to", false),
    ("switch to", false),
    ("change to", false),
    ("go with", false),
    ("go for", false),
    ("try using", false),
    ("try with", false),
    ("try", false),
    ("send this to", false),
    ("send it to", false),
    ("send to", false),
    ("hand this off to", false),
    ("hand it off to", false),
    ("hand this to", false),
    ("hand it to", false),
    ("hand off to", false),
    ("give this to", false),
    ("give it to", false),
    ("give that to", false),
    ("pass this to", false),
    ("pass it to", false),
    ("delegate this to", false),
    ("delegate to", false),
    ("run this on", false),
    ("run this with", false),
    ("run it on", false),
    ("run it with", false),
    ("do this with", false),
    ("do it with", false),
    ("answer with", false),
    ("keep using", true),
    ("stick with", true),
    ("stick to", true),
    ("stay with", true),
    ("default to", true),
    ("use", false),
    ("using", false),
    ("ask", false),
    ("pick", false),
    ("choose", false),
    ("prefer", false),
    ("coba pakai", false),
    ("coba pake", false),
    ("coba gunakan", false),
    ("coba", false),
    ("pakailah", false),
    ("pakai", false),
    ("pake", false),
    ("gunakanlah", false),
    ("gunakan", false),
    ("gunain", false),
    ("menggunakan", false),
    ("memakai", false),
    ("pindah ke", false),
    ("ganti ke", false),
    ("ganti pakai", false),
    ("ganti pake", false),
    ("alihkan ke", false),
    ("beralih ke", false),
    ("kirim ke", false),
    ("serahkan ke", false),
    ("kasih ke", false),
    ("lempar ke", false),
    ("oper ke", false),
    ("tanya ke", false),
    ("tanya", false),
    ("tetap pakai", true),
    ("tetap pake", true),
    ("pilih", false),
];

/// Verbs of "let codex handle this": a target comes between the verb and what it does.
pub(super) const LET_VERBS: &[&str] = &["let", "have", "biarkan", "biar", "suruh"];

/// What a target is let to do, the word right after it.
pub(super) const DOES: &[&str] = &[
    "handle", "do", "take", "review", "answer", "fix", "check", "write", "implement", "look", "try", "work", "run", "deal", "build",
    "debug", "refactor", "plan", "test", "explain", "solve", "finish", "yang", "kerjakan", "mengerjakan", "kerjain", "tangani",
    "menangani", "perbaiki", "benerin", "cek", "periksa", "jawab", "tulis", "buat", "bikin", "lanjutkan", "lanjut",
];

/// Words after `ask <target>` that make it an instruction even with more after them.
pub(super) const ASKING: &[&str] = &["about", "why", "what", "how", "whether", "if", "soal", "tentang", "kenapa", "apa", "gimana", "bagaimana", "mengenai"];

/// A head that rules a target out: "don't use", "jangan pakai", "avoid".
pub(super) struct Deny {
    pub(super) phrase: &'static str,
    /// It holds for the session ("never", "stop using").
    pub(super) lasting: bool,
    /// A verb must follow ("don't use", not "don't codex").
    pub(super) needs_verb: bool,
    /// Said in descriptions too ("without codex, the build fails"), so it counts only when
    /// nothing follows the target.
    pub(super) whole: bool,
}

const fn deny(phrase: &'static str, lasting: bool, needs_verb: bool, whole: bool) -> Deny {
    Deny { phrase, lasting, needs_verb, whole }
}

/// The heads that rule a target out.
pub(super) const DENY_HEADS: &[Deny] = &[
    deny("do not", false, true, false),
    deny("don't", false, true, false),
    deny("dont", false, true, false),
    deny("stop", true, true, false),
    deny("quit", true, true, false),
    deny("berhenti", true, true, false),
    deny("never", true, false, false),
    deny("no more", true, false, false),
    deny("jangan pernah", true, false, false),
    deny("jangan lagi", true, false, false),
    deny("jangan", false, false, false),
    deny("gak usah", false, false, false),
    deny("nggak usah", false, false, false),
    deny("ngga usah", false, false, false),
    deny("enggak usah", false, false, false),
    deny("ga usah", false, false, false),
    deny("gausah", false, false, false),
    deny("tidak usah", false, false, false),
    deny("tak usah", false, false, false),
    deny("gak perlu", false, false, false),
    deny("nggak perlu", false, false, false),
    deny("ga perlu", false, false, false),
    deny("tidak perlu", false, false, false),
    deny("avoid", false, false, false),
    deny("hindari", false, false, false),
    deny("without", false, false, true),
    deny("tanpa", false, false, true),
    deny("skip", false, false, false),
    deny("exclude", false, false, false),
    deny("drop", false, false, false),
    deny("ban", false, false, false),
    deny("leave out", false, false, false),
    deny("keep away from", false, false, false),
    deny("stay away from", false, false, false),
    deny("not", false, false, false),
    deny("no", false, false, false),
    deny("bukan", false, false, true),
];

/// Verbs after a deny head: "don't *use*", "jangan *pakai*".
pub(super) const DENY_VERBS: &[&str] = &[
    "route this to", "route it to", "route to", "routing to", "switch to", "go with", "send this to", "send it to", "use", "using",
    "ask", "asking", "pick", "choose", "pakai model", "pake model", "pakai", "pake", "gunakan", "gunain", "menggunakan", "memakai",
    "make", "tanya", "kirim ke", "pindah ke",
];

/// "Anything but": a verb may come first ("use anything but claude").
pub(super) const ALL_BUT_VERBS: &[&str] = &["use", "pick", "choose", "pakai", "pake", "gunakan", "pilih"];

/// Phrases that rule out what follows by choosing everything else.
pub(super) const ALL_BUT: &[&str] = &[
    "anything but", "anything except", "anything other than", "anything besides", "everything but", "everything except",
    "any model but", "any model except", "any model other than", "anyone but", "something other than", "something besides",
    "someone other than", "yang selain", "apa aja selain", "apa saja selain", "apapun selain", "model selain", "selain", "yang bukan",
];

/// Phrases that hand routing back. The `true` ones are said about many things, so they
/// count only as a whole sentence.
pub(super) const CLEARS: &[(&str, bool)] = &[
    ("go back to automatic routing", false),
    ("back to automatic routing", false),
    ("go back to auto", false),
    ("switch back to auto", false),
    ("back to automatic", false),
    ("back to auto", false),
    ("route automatically", false),
    ("auto again", false),
    ("use any model", false),
    ("use anything", false),
    ("use whatever", false),
    ("any model is fine", false),
    ("anything is fine", false),
    ("anything works", false),
    ("you choose", false),
    ("you pick", false),
    ("you decide", false),
    ("your choice", false),
    ("your call", false),
    ("it's up to you", false),
    ("up to you", false),
    ("reset routing", false),
    ("lupakan itu", false),
    ("lupakan saja", false),
    ("lupakan aja", false),
    ("lupakan", true),
    ("terserah kamu", false),
    ("terserah", true),
    ("kamu yang pilih", false),
    ("kamu pilih", false),
    ("kamu yang tentukan", false),
    ("pakai apa saja", false),
    ("pakai apa aja", false),
    ("pake apa aja", false),
    ("pakai apapun", false),
    ("balik ke auto", false),
    ("kembali ke auto", false),
    ("balik ke otomatis", false),
    ("kembali ke otomatis", false),
    ("otomatis lagi", false),
    ("otomatis aja", false),
    ("auto aja", false),
    ("auto lagi", false),
];

/// Separators in a list of targets: "codex or grok", "claude atau codex".
pub(super) const LIST: &[&str] = &["or", "nor", "and", ",", "atau", "dan", "maupun", "sama"];

/// Effort suffixes of model ids: `gemini-4-neon-low`.
pub(crate) const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];

/// Names of providers that are not their id: `gpt` is Codex.
pub(super) const ALIASES: &[(&str, kael_shared::ProviderId)] = &[
    ("gpt", kael_shared::ProviderId::Codex),
    ("openai", kael_shared::ProviderId::Codex),
    ("chatgpt", kael_shared::ProviderId::Codex),
    ("anthropic", kael_shared::ProviderId::Claude),
    ("xai", kael_shared::ProviderId::Grok),
];

/// Words that ask for uncensored turns' model on their own, as an adverb ("write it
/// uncensored") or a heading ("uncensored: …"), besides "use uncensored".
pub(super) const UNCENSORED_WORDS: &[&str] = &["uncensored", "unfiltered", "tanpa sensor"];

/// Words after a provider that name its tool, not a model: "claude code", "codex cli".
pub(super) const TOOL_WORDS: &[&str] = &["code", "cli"];
