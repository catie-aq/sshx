//! Serializable types sent and received by the web server.

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sshx_core::{Nid, Sid, Uid, Vid, Wid};

/// Real-time message conveying the position and size of a terminal.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsWinsize {
    /// The top-left x-coordinate of the window, offset from origin.
    pub x: i32,
    /// The top-left y-coordinate of the window, offset from origin.
    pub y: i32,
    /// The number of rows in the window.
    pub rows: u16,
    /// The number of columns in the terminal.
    pub cols: u16,
}

impl Default for WsWinsize {
    fn default() -> Self {
        WsWinsize {
            x: 0,
            y: 0,
            rows: 24,
            cols: 80,
        }
    }
}

/// Real-time message representing a sticky note on the canvas.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsNote {
    /// The x-coordinate of the note on the canvas.
    pub x: i32,
    /// The y-coordinate of the note on the canvas.
    pub y: i32,
    /// The text content of the note (HTML rich text).
    pub text: String,
    /// Color key: "yellow" | "pink" | "blue" | "green" | "purple"
    pub color: String,
    /// Whether the note is pinned (position locked).
    pub pinned: bool,
    /// Width of the note in pixels (0 = default 260px).
    #[serde(default)]
    pub w: u32,
    /// Height of the note in pixels (0 = auto).
    #[serde(default)]
    pub h: u32,
    /// Font family ID (e.g. "inter", "caveat"). Empty = default.
    #[serde(default)]
    pub font: String,
}

/// The content/kind of a canvas widget.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum WsWidgetKind {
    /// A pasted or uploaded image on the canvas.
    Image {
        /// URL of the image (served from /uploads/...).
        url: String,
        /// Optional alt text / filename.
        alt: String,
    },
    /// Embedded IDE editor (OpenVSCode Server in an iframe).
    IdeEditor {
        /// Human-readable workspace label.
        #[serde(rename = "workspaceLabel")]
        workspace_label: String,
        /// Unique IDE instance ID. Encoded in the proxy URL `/ide/s/{session}/{ide_id}/`.
        /// Defaults to 0 for legacy widgets created before multi-IDE support.
        #[serde(default, rename = "ideId")]
        ide_id: u32,
    },
}

/// A generic canvas widget with position and content.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsWidget {
    /// X position on the canvas.
    pub x: i32,
    /// Y position on the canvas.
    pub y: i32,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
    /// The kind and content of this widget.
    pub kind: WsWidgetKind,
    /// Whether this widget is collapsed to a compact mini view.
    #[serde(default)]
    pub collapsed: bool,
    /// User-set display name for this widget (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Real-time message providing information about a user.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsUser {
    /// The user's display name.
    pub name: String,
    /// Live coordinates of the mouse cursor, if available.
    pub cursor: Option<(i32, i32)>,
    /// Currently focused terminal window ID.
    pub focus: Option<Sid>,
    /// Whether the user has write permissions in the session.
    pub can_write: bool,
}

/// Metadata for an active video stream (screen share or offscreen browser).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsVideoStream {
    /// The user ID of the participant sharing their screen (None = offscreen browser).
    pub owner_uid: Option<Uid>,
    /// Human-readable label for the stream (e.g. "Alice's screen", "Browser").
    pub label: String,
    /// Whether this stream originates from an offscreen browser (sshx-browser).
    pub is_browser: bool,
    /// Canvas x position.
    #[serde(default)]
    pub x: i32,
    /// Canvas y position.
    #[serde(default)]
    pub y: i32,
    /// Widget width in pixels.
    #[serde(default = "default_video_w")]
    pub w: u32,
    /// Widget height in pixels.
    #[serde(default = "default_video_h")]
    pub h: u32,
}

fn default_video_w() -> u32 { 640 }
fn default_video_h() -> u32 { 400 }

/// ICE server configuration (STUN or TURN) for WebRTC.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsIceServer {
    /// One or more STUN/TURN URLs for this server.
    pub urls: Vec<String>,
    /// TURN username (None for STUN servers).
    pub username: Option<String>,
    /// TURN credential (None for STUN servers).
    pub credential: Option<String>,
}

/// ICE candidate for WebRTC negotiation.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsIceCandidate {
    /// The SDP candidate string.
    pub candidate: String,
    /// The SDP mid identifier.
    pub sdp_mid: Option<String>,
    /// The SDP m-line index.
    pub sdp_mline_index: Option<u16>,
}

/// IDE editor state for a single user (open files, cursors, selections, etc.).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsIdeState {
    /// Ordered list of open file paths (tab order).
    pub open_files: Vec<String>,
    /// Currently focused/active file path.
    pub active_file: Option<String>,
    /// Cursor positions: (path, line, col).
    pub cursors: Vec<(String, u32, u32)>,
    /// Selections: (path, startLine, startCol, endLine, endCol).
    pub selections: Vec<(String, u32, u32, u32, u32)>,
    /// Visible ranges: (path, startLine, endLine).
    pub visible_ranges: Vec<(String, u32, u32)>,
    /// Whether the sidebar is visible.
    pub sidebar_visible: bool,
    /// Active sidebar view: "explorer", "search", "git", etc.
    pub sidebar_view: Option<String>,
    /// Whether the bottom panel is visible.
    pub panel_visible: bool,
    /// Workspace folder name (for "project opened" sync).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_folder: Option<String>,
    /// Workspace folder path on the host machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
}

/// Edit lock state — simple mutex for collaborative editing.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WsEditLock {
    /// Who holds the lock (None = free).
    pub holder: Option<Uid>,
    /// Which file is locked.
    pub file: Option<String>,
    /// Expiry timestamp in milliseconds since epoch (auto-release).
    pub expires_at: u64,
}

impl Default for WsEditLock {
    fn default() -> Self {
        WsEditLock {
            holder: None,
            file: None,
            expires_at: 0,
        }
    }
}

/// A real-time message sent from the server over WebSocket.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub enum WsServer {
    /// Initial server message, with the user's ID and session metadata.
    Hello(Uid, String),
    /// The user's authentication was invalid.
    InvalidAuth(),
    /// A snapshot of all current users in the session.
    Users(Vec<(Uid, WsUser)>),
    /// Info about a single user in the session: joined, left, or changed.
    UserDiff(Uid, Option<WsUser>),
    /// Notification when the set of open shells has changed.
    Shells(Vec<(Sid, WsWinsize)>),
    /// Subscription results, in the form of terminal data chunks.
    Chunks(Sid, u64, Vec<Bytes>),
    /// Forward a latency measurement between the server and backend shell.
    ShellLatency(u64),
    /// Echo back a timestamp, for the the client's own latency measurement.
    Pong(u64),
    /// Alert the client of an application error.
    Error(String),
    /// Snapshot of all sticky notes when a client first connects.
    Notes(Vec<(Nid, WsNote)>),
    /// A single note was created, updated, or deleted (None = deleted).
    NoteDiff(Nid, Option<WsNote>),
    /// Snapshot of all canvas widgets when a client first connects.
    Widgets(Vec<(Wid, WsWidget)>),
    /// A single widget was created, moved, or removed (None = removed).
    WidgetDiff(Wid, Option<WsWidget>),
    /// Snapshot of all shell names when a client first connects.
    ShellNames(Vec<(Sid, String)>),
    /// A single shell name was set or cleared.
    ShellNameDiff(Sid, String),
    /// Snapshot of all active video streams on connect.
    VideoStreams(Vec<(Vid, WsVideoStream)>),
    /// A single video stream was added or removed (None = removed).
    VideoStreamDiff(Vid, Option<WsVideoStream>),
    /// Relay a WebRTC offer from a sharer to a viewer. (vid, target_uid, sdp)
    RtcOffer(Vid, Uid, String),
    /// Relay a WebRTC answer from a viewer to a sharer. (vid, target_uid, sender_uid, sdp)
    RtcAnswer(Vid, Uid, Uid, String),
    /// Relay an ICE candidate between peers. (vid, target_uid, sender_uid, candidate)
    RtcIce(Vid, Uid, Uid, WsIceCandidate),
    /// Current controller of an offscreen browser stream (None = no one).
    BrowserControlStatus(Vid, Option<Uid>),
    /// ICE server configuration for WebRTC (STUN/TURN). Sent once after Hello.
    IceServers(Vec<WsIceServer>),
    /// A raw VP8 video frame from a browser stream. (vid, timestamp_us, data, keyframe)
    BrowserFrame(Vid, u64, Bytes, bool),
    /// Whether the CLI client has IDE (OpenVSCode Server) support available.
    IdeAvailable(bool),
    /// Snapshot of all IDE states when a client first connects (keyed by Wid).
    IdeStates(Vec<(Wid, WsIdeState)>),
    /// A single IDE widget's state was updated or removed (None = removed).
    IdeStateDiff(Wid, Option<WsIdeState>),
    /// Current edit lock state.
    EditLock(WsEditLock),
    /// Progress of a file upload: (upload id, bytes saved, final path once
    /// complete, error message if it failed).
    FileUploadStatus(u32, u64, String, String),
}

/// A real-time message sent from the client over WebSocket.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub enum WsClient {
    /// Authenticate the user's encryption key by zeros block and write password
    /// (if provided).
    Authenticate(Bytes, Option<Bytes>),
    /// Set the name of the current user.
    SetName(String),
    /// Send real-time information about the user's cursor.
    SetCursor(Option<(i32, i32)>),
    /// Set the currently focused shell.
    SetFocus(Option<Sid>),
    /// Create a new shell.
    Create(i32, i32),
    /// Close a specific shell.
    Close(Sid),
    /// Move a shell window to a new position and focus it.
    Move(Sid, Option<WsWinsize>),
    /// Add user data to a given shell.
    Data(Sid, Bytes, u64),
    /// Subscribe to a shell, starting at a given chunk index.
    Subscribe(Sid, u64),
    /// Send a ping to the server, for latency measurement.
    Ping(u64),
    /// Create a new sticky note at canvas position (x, y).
    CreateNote(i32, i32),
    /// Replace all fields of an existing note.
    UpdateNote(Nid, WsNote),
    /// Delete a sticky note by ID.
    DeleteNote(Nid),
    /// Move a widget to a new canvas position.
    MoveWidget(Wid, i32, i32),
    /// Resize a widget to new pixel dimensions.
    ResizeWidget(Wid, u32, u32),
    /// Remove a widget from the canvas.
    CloseWidget(Wid),
    /// Toggle the collapsed state of a widget.
    SetWidgetCollapsed(Wid, bool),
    /// Set a human-readable name for a shell window.
    SetShellName(Sid, String),
    /// Set a user-defined name for a canvas widget.
    SetWidgetName(Wid, String),
    /// Begin sharing the current user's screen (creates a new video stream).
    StartScreenShare,
    /// Stop sharing the current user's screen.
    StopScreenShare,
    /// Close a specific video stream for everyone.
    CloseStream(Vid),
    /// Start watching a video stream (triggers offer/answer flow).
    WatchStream(Vid),
    /// Stop watching a video stream.
    UnwatchStream(Vid),
    /// Send a WebRTC offer to a specific peer. (vid, target_uid, sdp)
    SendRtcOffer(Vid, Uid, String),
    /// Send a WebRTC answer to a specific peer. (vid, target_uid, sdp)
    SendRtcAnswer(Vid, Uid, String),
    /// Send an ICE candidate to a specific peer. (vid, target_uid, candidate)
    SendRtcIce(Vid, Uid, WsIceCandidate),
    /// Move a video stream widget to a new canvas position.
    MoveVideoStream(Vid, i32, i32),
    /// Resize a video stream widget.
    ResizeVideoStream(Vid, u32, u32),
    /// Forward a mouse/keyboard event to the offscreen browser controller.
    BrowserInput(Vid, String),
    /// Request exclusive control of an offscreen browser stream.
    RequestBrowserControl(Vid),
    /// Release control of an offscreen browser stream.
    ReleaseBrowserControl(Vid),
    /// Create an image widget at canvas position (x, y) with URL, alt text, and optional filename for auto-push.
    CreateImageWidget(i32, i32, String, String, Option<String>),
    /// Push an ImageWidget's image to the CLI with the given filename. (wid, new_name, old_name)
    PushImageWidget(Wid, String, String),
    /// Open an IDE editor widget at canvas position (x, y) with a workspace label.
    OpenIdeEditor(i32, i32, String),
    /// Report local IDE editor state, scoped by widget ID.
    UpdateIdeState(Wid, WsIdeState),
    /// Request the edit lock on a file path.
    RequestEditLock(String),
    /// Explicitly release the edit lock.
    ReleaseEditLock,
    /// Send one chunk of a file dropped onto the canvas, to be saved by the CLI.
    UploadChunk(WsUploadChunk),
}

/// One chunk of a file uploaded from the browser, relayed as-is to the CLI.
///
/// Chunks of an upload are sent in order, starting at `pos == 0`. The data is
/// end-to-end encrypted: stream 0x300000000, offset `enc_base + pos`.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WsUploadChunk {
    /// Upload ID, chosen at random by the browser.
    pub id: u32,
    /// Original filename.
    pub name: String,
    /// Total file size in bytes.
    pub size: u64,
    /// Byte position of this chunk in the file.
    pub pos: u64,
    /// Encryption offset base for this upload.
    pub enc_base: u64,
    /// Encrypted chunk bytes.
    pub data: Bytes,
}
