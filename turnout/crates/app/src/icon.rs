//! Turnout's own icons: 5x5 dot glyphs, plus the providers' own marks. Each is served as an SVG
//! from [`Assets`] and tinted with the text colour, so it follows the text it sits beside:
//! the box is 1.25 times the font size and the dots keep 1/16 of it clear on each edge.

use std::borrow::Cow;

use gpui::{svg, AssetSource, Hsla, IntoElement, Pixels, SharedString, Styled, Svg};

/// A dot icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Icon {
    Plus,
    Minus,
    Search,
    Attach,
    Send,
    Stop,
    Auto,
    Effort,
    Orchestrate,
    Ask,
    Edit,
    Plan,
    AutoMode,
    Folder,
    Settings,
    Copy,
    Rewind,
    Changes,
    Workers,
    PanelLeft,
    More,
    Pin,
    Done,
    Failed,
    NeedsYou,
    Running,
    PanelRight,
    ChevronRight,
    ChevronLeft,
    ChevronDown,
    ChevronUp,
    ChevronsLeft,
    ChevronsRight,
    ChevronsUpdown,
    Branch,
    File,
    FileText,
    At,
    ArrowRight,
    ArrowLeft,
    ArrowDown,
    Close,
    Terminal,
    Layers,
    Image,
    Video,
    Log,
    Clipboard,
    Open,
    Tag,
    Brain,
    Download,
    Archive,
    Sun,
    Moon,
    Trash,
    Select,
    Chat,
}

impl Icon {
    /// Every icon.
    pub const ALL: [Icon; 58] = [
        Icon::Plus,
        Icon::Minus,
        Icon::Search,
        Icon::Attach,
        Icon::Send,
        Icon::Stop,
        Icon::Auto,
        Icon::Effort,
        Icon::Orchestrate,
        Icon::Ask,
        Icon::Edit,
        Icon::Plan,
        Icon::AutoMode,
        Icon::Folder,
        Icon::Settings,
        Icon::Copy,
        Icon::Rewind,
        Icon::Changes,
        Icon::Workers,
        Icon::PanelLeft,
        Icon::More,
        Icon::Pin,
        Icon::Done,
        Icon::Failed,
        Icon::NeedsYou,
        Icon::Running,
        Icon::PanelRight,
        Icon::ChevronRight,
        Icon::ChevronLeft,
        Icon::ChevronDown,
        Icon::ChevronUp,
        Icon::ChevronsLeft,
        Icon::ChevronsRight,
        Icon::ChevronsUpdown,
        Icon::Branch,
        Icon::File,
        Icon::FileText,
        Icon::At,
        Icon::ArrowRight,
        Icon::ArrowLeft,
        Icon::ArrowDown,
        Icon::Close,
        Icon::Terminal,
        Icon::Layers,
        Icon::Image,
        Icon::Video,
        Icon::Log,
        Icon::Clipboard,
        Icon::Open,
        Icon::Tag,
        Icon::Brain,
        Icon::Download,
        Icon::Archive,
        Icon::Sun,
        Icon::Moon,
        Icon::Trash,
        Icon::Select,
        Icon::Chat,
    ];

    /// Its name in the design.
    pub fn name(self) -> &'static str {
        match self {
            Icon::Plus => "plus",
            Icon::Minus => "minus",
            Icon::Search => "search",
            Icon::Attach => "attach",
            Icon::Send => "send",
            Icon::Stop => "stop",
            Icon::Auto => "auto",
            Icon::Effort => "effort",
            Icon::Orchestrate => "orchestrate",
            Icon::Ask => "ask",
            Icon::Edit => "edit",
            Icon::Plan => "plan",
            Icon::AutoMode => "auto-mode",
            Icon::Folder => "folder",
            Icon::Settings => "settings",
            Icon::Copy => "copy",
            Icon::Rewind => "rewind",
            Icon::Changes => "changes",
            Icon::Workers => "workers",
            Icon::PanelLeft => "panel-left",
            Icon::More => "more",
            Icon::Pin => "pin",
            Icon::Done => "done",
            Icon::Failed => "failed",
            Icon::NeedsYou => "needs-you",
            Icon::Running => "running",
            Icon::PanelRight => "panel-right",
            Icon::ChevronRight => "chevron-right",
            Icon::ChevronLeft => "chevron-left",
            Icon::ChevronDown => "chevron-down",
            Icon::ChevronUp => "chevron-up",
            Icon::ChevronsLeft => "chevrons-left",
            Icon::ChevronsRight => "chevrons-right",
            Icon::ChevronsUpdown => "chevrons-updown",
            Icon::Branch => "branch",
            Icon::File => "file",
            Icon::FileText => "file-text",
            Icon::At => "at",
            Icon::ArrowRight => "arrow-right",
            Icon::ArrowLeft => "arrow-left",
            Icon::ArrowDown => "arrow-down",
            Icon::Close => "close",
            Icon::Terminal => "terminal",
            Icon::Layers => "layers",
            Icon::Image => "image",
            Icon::Video => "video",
            Icon::Log => "log",
            Icon::Clipboard => "clipboard",
            Icon::Open => "open",
            Icon::Tag => "tag",
            Icon::Brain => "brain",
            Icon::Download => "download",
            Icon::Archive => "archive",
            Icon::Sun => "sun",
            Icon::Moon => "moon",
            Icon::Trash => "trash",
            Icon::Select => "select",
            Icon::Chat => "chat",
        }
    }

    /// The SVG body inside a 24x24 viewBox (stroke="black" by default).
    pub fn svg_body(self) -> &'static str {
        match self {
            Icon::Plus => r#"<path d="M12 5v14M5 12h14"/>"#,
            Icon::Minus => r#"<path d="M5 12h14"/>"#,
            Icon::Search => r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#,
            Icon::Attach => r#"<path d="m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.57-8.57A4 4 0 1 1 18 8.84l-8.59 8.57a2 2 0 0 1-2.83-2.83l8.49-8.48"/>"#,
            Icon::Send => r#"<path d="M12 19V5M5 12l7-7 7 7"/>"#,
            Icon::Stop => r#"<rect x="6" y="6" width="12" height="12" rx="2" fill="black" stroke="none"/>"#,
            Icon::Auto => r#"<path d="M12 5l1.9 5.1L19 12l-5.1 1.9L12 19l-1.9-5.1L5 12l5.1-1.9Z"/>"#,
            Icon::Effort => r#"<path d="M4 19v-3M9 19v-6M14 19V9M19 19V5"/>"#,
            Icon::Orchestrate => r#"<circle cx="12" cy="5" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M12 7.5v3.5M12 11l-4.5 4.5M12 11l4.5 4.5"/>"#,
            Icon::Ask => r#"<circle cx="12" cy="12" r="9"/><path d="M9.5 9.5a2.5 2.5 0 0 1 4.8.8c0 1.7-2.3 2.2-2.3 3.7"/><circle cx="12" cy="17" r="1" fill="black" stroke="none"/>"#,
            Icon::Edit => r#"<path d="M17 3a2.83 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/>"#,
            Icon::Plan => r#"<path d="M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01"/>"#,
            Icon::AutoMode => r#"<path d="M13 2 4 14h7l-1 8 9-12h-7l1-8Z"/>"#,
            Icon::Folder => r#"<path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>"#,
            Icon::Settings => r#"<circle cx="12" cy="12" r="3"/><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2Z"/>"#,
            Icon::Copy => r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#,
            Icon::Rewind => r#"<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/>"#,
            Icon::Changes => r#"<path d="M12 4v10M7 9h10M7 19h10"/>"#,
            Icon::Workers => r#"<circle cx="9" cy="8" r="3"/><path d="M3 20a6 6 0 0 1 12 0"/><circle cx="17" cy="9" r="2.5"/><path d="M21 20a4.5 4.5 0 0 0-4-4.5"/>"#,
            Icon::PanelLeft => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>"#,
            Icon::More => r#"<circle cx="5" cy="12" r="1.5" fill="black" stroke="none"/><circle cx="12" cy="12" r="1.5" fill="black" stroke="none"/><circle cx="19" cy="12" r="1.5" fill="black" stroke="none"/>"#,
            Icon::Pin => r#"<path d="M12 17v5M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16h14v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6a1 1 0 0 1 1-1h.5V3h-9v2H8a1 1 0 0 1 1 1Z"/>"#,
            Icon::Done => r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#,
            Icon::Failed => r#"<path d="M6 6l12 12M18 6 6 18"/>"#,
            Icon::NeedsYou => r#"<circle cx="12" cy="12" r="9"/><path d="M12 8v5"/><circle cx="12" cy="16.5" r="1" fill="black" stroke="none"/>"#,
            Icon::Running => r#"<path d="M12 2v4M12 18v4M4.93 4.93l2.83 2.83M16.24 16.24l2.83 2.83M2 12h4M18 12h4M4.93 19.07l2.83-2.83M16.24 7.76l2.83-2.83"/>"#,
            Icon::PanelRight => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/>"#,
            Icon::ChevronRight => r#"<path d="m9 6 6 6-6 6"/>"#,
            Icon::ChevronLeft => r#"<path d="m15 6-6 6 6 6"/>"#,
            Icon::ChevronDown => r#"<path d="m6 9 6 6 6-6"/>"#,
            Icon::ChevronUp => r#"<path d="m6 15 6-6 6 6"/>"#,
            Icon::ChevronsLeft => r#"<path d="m11 17-5-5 5-5M18 17l-5-5 5-5"/>"#,
            Icon::ChevronsRight => r#"<path d="m13 17 5-5-5-5M6 17l5-5-5-5"/>"#,
            Icon::ChevronsUpdown => r#"<path d="m7 15 5 5 5-5M7 9l5-5 5 5"/>"#,
            Icon::Branch => r#"<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="8" r="2.5"/><circle cx="6" cy="18" r="2.5"/><path d="M6 8.5v7M18 10.5c0 4-12 2-12 5"/>"#,
            Icon::File => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Z"/><path d="M14 2v6h6"/>"#,
            Icon::FileText => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Z"/><path d="M14 2v6h6M8 13h8M8 17h6"/>"#,
            Icon::At => r#"<circle cx="12" cy="12" r="4"/><path d="M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-4 8"/>"#,
            Icon::ArrowRight => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
            Icon::ArrowLeft => r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#,
            Icon::ArrowDown => r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#,
            Icon::Close => r#"<path d="M6 6l12 12M18 6 6 18"/>"#,
            Icon::Terminal => r#"<path d="m4 17 6-5-6-5M12 19h8"/>"#,
            Icon::Layers => r#"<path d="m12 2 9 5-9 5-9-5 9-5Z"/><path d="m3 12 9 5 9-5M3 17l9 5 9-5"/>"#,
            Icon::Image => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8.5" cy="9.5" r="1.5" fill="black" stroke="none"/><path d="m21 16-5-5L5 20"/>"#,
            Icon::Video => r#"<rect x="3" y="5" width="13" height="14" rx="2"/><path d="m16 10 5-3v10l-5-3Z"/>"#,
            Icon::Log => r#"<path d="M4 6h16M4 12h12M4 18h8"/>"#,
            Icon::Clipboard => r#"<rect x="8" y="2" width="8" height="4" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>"#,
            Icon::Open => r#"<path d="M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#,
            Icon::Tag => r#"<path d="M12.59 2.59A2 2 0 0 0 11.17 2H4a2 2 0 0 0-2 2v7.17a2 2 0 0 0 .59 1.42l9 9a2 2 0 0 0 2.82 0l7.17-7.17a2 2 0 0 0 0-2.82Z"/><circle cx="7.5" cy="7.5" r="1.2" fill="black" stroke="none"/>"#,
            Icon::Brain => r#"<path d="M12 4.5a2.5 2.5 0 0 0-4.96-.46 2.5 2.5 0 0 0-1.98 3 2.5 2.5 0 0 0-1.32 4.24 3 3 0 0 0 .34 5.58 2.5 2.5 0 0 0 2.96 3.08A2.5 2.5 0 0 0 12 19.5ZM12 4.5a2.5 2.5 0 0 1 4.96-.46 2.5 2.5 0 0 1 1.98 3 2.5 2.5 0 0 1 1.32 4.24 3 3 0 0 1-.34 5.58 2.5 2.5 0 0 1-2.96 3.08A2.5 2.5 0 0 1 12 19.5Z"/>"#,
            Icon::Download => r#"<path d="M12 3v12M7 10l5 5 5-5M5 20h14"/>"#,
            Icon::Archive => r#"<rect x="3" y="4" width="18" height="4" rx="1"/><path d="M5 8v11a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8M10 12h4"/>"#,
            Icon::Sun => r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"/>"#,
            Icon::Moon => r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#,
            Icon::Trash => r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"/>"#,
            Icon::Select => r#"<rect x="4" y="4" width="16" height="16" rx="3"/><path d="m8.5 12.5 2.5 2.5 4.5-5"/>"#,
            Icon::Chat => r#"<path d="M20 4H4a1.5 1.5 0 0 0-1.5 1.5v10A1.5 1.5 0 0 0 4 17h3v3.500l4.500-3.500H20a1.500 1.500 0 0 0 1.500-1.500v-10A1.500 1.500 0 0 0 20 4Z"/>"#,
        }
    }

    fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|i| i.name() == name)
    }

    /// The icon at `size` in `color`.
    pub fn view(self, size: Pixels, color: impl Into<Hsla>) -> Svg {
        svg()
            .path(SharedString::from(format!("icon/{}.svg", self.name())))
            .size(size)
            .flex_none()
            .text_color(color.into())
    }
}

/// A provider's own mark, flat, in the same box as the dot icons. Providers without a mark of
/// their own show the Auto glyph.
pub fn provider(id: &str, size: Pixels, color: impl Into<Hsla>) -> impl IntoElement {
    let path = match id {
        "claude" | "codex" | "antigravity" | "deepseek" | "grok" | "oathbreaker" | "nanogpt" => {
            format!("provider/{id}.svg")
        }
        _ => format!("icon/{}.svg", Icon::Auto.name()),
    };
    svg()
        .path(SharedString::from(path))
        .size(size)
        .flex_none()
        .text_color(color.into())
}

const CLAUDE: &str = "M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z";
const ANTIGRAVITY: &str = "M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z";
const DEEPSEEK: &str = "M23.748 4.482c-.254-.124-.364.113-.512.234-.051.039-.094.09-.137.136-.372.397-.806.657-1.373.626-.829-.046-1.537.214-2.163.848-.133-.782-.575-1.248-1.247-1.548-.352-.156-.708-.311-.955-.65-.172-.241-.219-.51-.305-.774-.055-.16-.11-.323-.293-.35-.2-.031-.278.136-.356.276-.313.572-.434 1.202-.422 1.84.027 1.436.633 2.58 1.838 3.393.137.093.172.187.129.323-.082.28-.18.552-.266.833-.055.179-.137.217-.329.14a5.526 5.526 0 01-1.736-1.18c-.857-.828-1.631-1.742-2.597-2.458a11.365 11.365 0 00-.689-.471c-.985-.957.13-1.743.388-1.836.27-.098.093-.432-.779-.428-.872.004-1.67.295-2.687.684a3.055 3.055 0 01-.465.137 9.597 9.597 0 00-2.883-.102c-1.885.21-3.39 1.102-4.497 2.623C.082 8.606-.231 10.684.152 12.850c.403 2.284 1.569 4.175 3.360 5.653 1.858 1.533 3.997 2.284 6.438 2.140 1.482-.085 3.133-.284 4.994-1.860.47.234.962.327 1.780.397.63.059 1.236-.03 1.705-.128.735-.156.684-.837.419-.961-2.155-1.004-1.682-.595-2.113-.926 1.096-1.296 2.746-2.642 3.392-7.003.05-.347.007-.565 0-.845-.004-.17.035-.237.23-.256a4.173 4.173 0 001.545-.475c1.396-.763 1.960-2.015 2.093-3.517.02-.23-.004-.467-.247-.588zM11.581 18c-2.089-1.642-3.102-2.183-3.520-2.160-.392.024-.321.471-.235.763.09.288.207.486.371.739.114.167.192.416-.113.603-.673.416-1.842-.14-1.897-.167-1.361-.802-2.5-1.860-3.301-3.307-.774-1.393-1.224-2.887-1.298-4.482-.02-.386.093-.522.477-.592a4.696 4.696 0 011.529-.039c2.132.312 3.946 1.265 5.468 2.774.868.86 1.525 1.887 2.202 2.891.72 1.066 1.494 2.082 2.48 2.914.348.292.625.514.891.677-.802.09-2.140.11-3.054-.614zm1-6.44a.306.306 0 01.415-.287.302.302 0 01.2.288.306.306 0 01-.31.307.303.303 0 01-.304-.308zm3.11 1.596c-.2.081-.399.151-.59.16a1.245 1.245 0 01-.798-.254c-.274-.23-.47-.358-.552-.758a1.73 1.73 0 01.016-.588c.07-.327-.008-.537-.239-.727-.187-.156-.426-.199-.688-.199a.559.559 0 01-.254-.078c-.11-.054-.2-.19-.114-.358.028-.054.16-.186.192-.21.356-.202.767-.136 1.146.016.352.144.618.408 1.001.782.391.451.462.576.685.914.176.265.336.537.445.848.067.195-.019.354-.25.452z";
const GROK: &str = "M9.27 15.29l7.978-5.897c.391-.29.95-.177 1.137.272.98 2.369.542 5.215-1.41 7.169-1.951 1.954-4.667 2.382-7.149 1.406l-2.711 1.257c3.889 2.661 8.611 2.003 11.562-.953 2.341-2.344 3.066-5.539 2.388-8.42l.006.007c-.983-4.232.242-5.924 2.75-9.383.06-.082.12-.164.179-.248l-3.301 3.305v-.01L9.267 15.292M7.623 16.723c-2.792-2.67-2.31-6.801.071-9.184 1.761-1.763 4.647-2.483 7.166-1.425l2.705-1.25a7.808 7.808 0 00-1.829-1A8.975 8.975 0 005.984 5.83c-2.533 2.536-3.33 6.436-1.962 9.764 1.022 2.487-.653 4.246-2.34 6.022-.599.63-1.199 1.259-1.682 1.925l7.62-6.815";
const CODEX: &str = "M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z";
const OATHBREAKER: &str = "M12 4l7 4v5.5l-3.5-2V10L12 8l-3.5 2v4l3.5 2 3.5-2 3.5 2-7 4-7-4V8l7-4ZM11 10l4 2.25-4 2.25V10Z";
/// NanoGPT's iceberg mark: its six facets, traced from the logo on nano-gpt.com into one flat shape.
const NANOGPT: &str = "M13.96 1.02 18.79 8.49 6.31 12.4 9.53 4.06ZM6.31 13.21 18.79 9.24 12.35 22.98ZM4.58 5.85 7.51 7.05 5.5 12.35 1.25 10.22ZM2.46 11.77 5.33 12.57 5.9 13.5 8.95 19.25ZM16.77 3.78 17.35 3.2 22.12 9.36 19.53 8.61ZM19.59 9.24 22.7 10.62 14.36 20.86Z";

/// The SVG for a crisp stroke icon in a 24x24 box.
pub fn icon_svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    )
}

fn mark_svg(path: &str) -> String {
    mark_svg_scaled(path, 1.0)
}

/// A mark grown about the centre of the 24-unit grid, for glyphs drawn smaller than the grid.
fn mark_svg_scaled(path: &str, scale: f32) -> String {
    let pad = 1.7;
    let side = 24.0 + pad * 2.0;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}"><path transform="translate(12 12) scale({}) translate(-12 -12)" d="{}" fill="black" fill-rule="evenodd" clip-rule="evenodd"/></svg>"#,
        -pad, -pad, side, side, scale, path
    )
}

/// Serves the icons to GPUI.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let svg = if let Some(name) = path
            .strip_prefix("icon/")
            .and_then(|p| p.strip_suffix(".svg"))
        {
            Icon::by_name(name).map(|i| icon_svg(i.svg_body()))
        } else {
            match path {
                "provider/claude.svg" => Some(mark_svg(CLAUDE)),
                "provider/codex.svg" => Some(mark_svg(CODEX)),
                "provider/antigravity.svg" => Some(mark_svg(ANTIGRAVITY)),
                "provider/deepseek.svg" => Some(mark_svg(DEEPSEEK)),
                "provider/grok.svg" => Some(mark_svg(GROK)),
                "provider/oathbreaker.svg" => Some(mark_svg_scaled(OATHBREAKER, 1.5)),
                "provider/nanogpt.svg" => Some(mark_svg(NANOGPT)),
                _ => None,
            }
        };
        Ok(svg.map(|s| Cow::Owned(s.into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_unique_name_and_svg() {
        let mut names: Vec<_> = Icon::ALL.iter().map(|i| i.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Icon::ALL.len());
        assert!(Icon::ALL.iter().all(|i| !i.svg_body().is_empty()));
    }

    #[test]
    fn assets_serve_icons_and_marks() {
        let a = Assets;
        assert!(matches!(a.load("icon/plus.svg"), Ok(Some(_))));
        assert!(matches!(a.load("provider/claude.svg"), Ok(Some(_))));
        assert!(matches!(a.load("provider/oathbreaker.svg"), Ok(Some(_))));
        assert!(matches!(a.load("provider/nanogpt.svg"), Ok(Some(_))));
        assert!(matches!(a.load("icon/nope.svg"), Ok(None)));
        assert!(icon_svg(Icon::Plus.svg_body()).contains("stroke=\"black\""));
    }
}
