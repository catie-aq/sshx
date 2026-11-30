type Sid = number; // u32
type Uid = number; // u32
type Nid = number; // u32
type Wid = number; // u32
type Vid = number; // u32

/** The kind/content of a canvas widget. */
export type WsWidgetKind =
  | { type: "image"; url: string; alt: string }
  | { type: "ideEditor"; workspaceLabel: string; ideId: number };

/** A generic canvas widget. */
export type WsWidget = {
  x: number;
  y: number;
  w: number;
  h: number;
  kind: WsWidgetKind;
  /** Whether this widget is collapsed to a compact mini view. */
  collapsed: boolean;
  /** User-set display name for this widget (optional). */
  name?: string;
};

/** Metadata for an active video stream (screen share or offscreen browser). */
export type WsVideoStream = {
  ownerUid: Uid | null;
  label: string;
  isBrowser: boolean;
  x: number;
  y: number;
  w: number;
  h: number;
};

/** ICE server configuration (STUN or TURN) for WebRTC. */
export type WsIceServer = {
  urls: string[];
  username?: string;
  credential?: string;
};

/** ICE candidate for WebRTC negotiation. */
export type WsIceCandidate = {
  candidate: string;
  sdpMid: string | null;
  sdpMlineIndex: number | null;
};

/** Sticky note on the canvas, see the Rust version. */
export type WsNote = {
  x: number;
  y: number;
  text: string;
  color: string;
  pinned: boolean;
  /** Width in pixels (0 = default 260px). */
  w: number;
  /** Height in pixels (0 = auto). */
  h: number;
  /** Font family ID (e.g. "inter", "caveat"). Empty = default. */
  font: string;
};

/** IDE editor state for a single user (open files, cursors, selections). */
export type WsIdeState = {
  openFiles: string[];
  activeFile: string | null;
  /** Cursor positions: [path, line, col]. */
  cursors: [string, number, number][];
  /** Selections: [path, startLine, startCol, endLine, endCol]. */
  selections: [string, number, number, number, number][];
  /** Visible ranges: [path, startLine, endLine]. */
  visibleRanges: [string, number, number][];
  sidebarVisible: boolean;
  sidebarView: string | null;
  panelVisible: boolean;
  /** Workspace folder name (for "project opened" sync). */
  workspaceFolder?: string | null;
  /** Workspace folder path on the host machine. */
  workspacePath?: string | null;
};

/** Edit lock state — simple mutex for collaborative editing. */
export type WsEditLock = {
  holder: Uid | null;
  file: string | null;
  /** Expiry timestamp in ms since epoch. */
  expiresAt: number;
};

/** Position and size of a window, see the Rust version. */
export type WsWinsize = {
  x: number;
  y: number;
  rows: number;
  cols: number;
};

/** Information about a user, see the Rust version */
export type WsUser = {
  name: string;
  cursor: [number, number] | null;
  focus: number | null;
  canWrite: boolean;
};

/** Server message type, see the Rust version. */
export type WsServer = {
  hello?: [Uid, string];
  invalidAuth?: [];
  users?: [Uid, WsUser][];
  userDiff?: [Uid, WsUser | null];
  shells?: [Sid, WsWinsize][];
  chunks?: [Sid, number, Uint8Array[]];
  shellLatency?: number | bigint;
  pong?: number | bigint;
  error?: string;
  notes?: [Nid, WsNote][];
  noteDiff?: [Nid, WsNote | null];
  widgets?: [Wid, WsWidget][];
  widgetDiff?: [Wid, WsWidget | null];
  /** Snapshot of all shell names on connect. */
  shellNames?: [Sid, string][];
  /** A single shell name was set. */
  shellNameDiff?: [Sid, string];
  /** Snapshot of all active video streams on connect. */
  videoStreams?: [Vid, WsVideoStream][];
  /** A single video stream was added or removed (null = removed). */
  videoStreamDiff?: [Vid, WsVideoStream | null];
  /** Relay a WebRTC offer. [vid, targetUid, sdp] */
  rtcOffer?: [Vid, Uid, string];
  /** Relay a WebRTC answer. [vid, targetUid, senderUid, sdp] */
  rtcAnswer?: [Vid, Uid, Uid, string];
  /** Relay an ICE candidate. [vid, targetUid, senderUid, candidate] */
  rtcIce?: [Vid, Uid, Uid, WsIceCandidate];
  /** Current controller of an offscreen browser stream (null = no one). */
  browserControlStatus?: [Vid, Uid | null];
  /** ICE server configuration for WebRTC (STUN/TURN). Sent once after Hello. */
  iceServers?: WsIceServer[];
  /** A raw VP8 video frame from a browser stream. [vid, timestamp_us, data, is_keyframe] */
  browserFrame?: [Vid, bigint, Uint8Array, boolean];
  /** Whether the CLI client has IDE (OpenVSCode Server) support available. */
  ideAvailable?: boolean;
  /** Snapshot of all IDE states on connect (keyed by Wid). */
  ideStates?: [Wid, WsIdeState][];
  /** A single IDE widget's state was updated or removed (null = removed). */
  ideStateDiff?: [Wid, WsIdeState | null];
  /** Current edit lock state. */
  editLock?: WsEditLock;
  /** Progress of a file upload: [id, bytesSaved, pathOnceDone, error]. */
  fileUploadStatus?: [number, number | bigint, string, string];
};

/** Client message type, see the Rust version. */
export type WsClient = {
  authenticate?: [Uint8Array, Uint8Array | null];
  setName?: string;
  setCursor?: [number, number] | null;
  setFocus?: number | null;
  create?: [number, number];
  close?: Sid;
  move?: [Sid, WsWinsize | null];
  data?: [Sid, Uint8Array, bigint];
  subscribe?: [Sid, number];
  ping?: bigint;
  createNote?: [number, number];
  updateNote?: [Nid, WsNote];
  deleteNote?: Nid;
  moveWidget?: [Wid, number, number];
  resizeWidget?: [Wid, number, number];
  closeWidget?: Wid;
  /** Toggle the collapsed state of a widget. */
  setWidgetCollapsed?: [Wid, boolean];
  /** Set a human-readable name for a shell window. */
  setShellName?: [Sid, string];
  /** Set a user-defined name for a canvas widget. */
  setWidgetName?: [Wid, string];
  /** Begin sharing the current user's screen. */
  startScreenShare?: true;
  /** Stop sharing the current user's screen. */
  stopScreenShare?: true;
  /** Close a specific video stream for everyone. */
  closeStream?: Vid;
  /** Start watching a video stream (triggers offer/answer flow). */
  watchStream?: Vid;
  /** Stop watching a video stream. */
  unwatchStream?: Vid;
  /** Send a WebRTC offer to a specific peer. [vid, targetUid, sdp] */
  sendRtcOffer?: [Vid, Uid, string];
  /** Send a WebRTC answer to a specific peer. [vid, targetUid, sdp] */
  sendRtcAnswer?: [Vid, Uid, string];
  /** Send an ICE candidate to a specific peer. [vid, targetUid, candidate] */
  sendRtcIce?: [Vid, Uid, WsIceCandidate];
  /** Move a video stream widget to a new canvas position. */
  moveVideoStream?: [Vid, number, number];
  /** Resize a video stream widget. */
  resizeVideoStream?: [Vid, number, number];
  /** Forward a mouse/keyboard event to the offscreen browser. [vid, jsonEvent] */
  browserInput?: [Vid, string];
  /** Request exclusive control of an offscreen browser stream. */
  requestBrowserControl?: Vid;
  /** Release control of an offscreen browser stream. */
  releaseBrowserControl?: Vid;
  /** Create an image widget at canvas position (x, y) with URL, alt text, and optional filename for auto-push. */
  createImageWidget?: [number, number, string, string, string | null];
  /** Push an ImageWidget's image to the CLI with a given filename. [wid, newName, oldName] */
  pushImageWidget?: [Wid, string, string];
  /** Open an IDE editor widget at canvas position (x, y) with workspace label. */
  openIdeEditor?: [number, number, string];
  /** Report local IDE editor state, scoped by widget ID. */
  updateIdeState?: [Wid, WsIdeState];
  /** Request the edit lock on a file path. */
  requestEditLock?: string;
  /** Explicitly release the edit lock. */
  releaseEditLock?: true;
  /** One chunk of a file dropped onto the canvas, saved by the CLI on the host. */
  uploadChunk?: WsUploadChunk;
};

/** A chunk of an uploaded file, see WsUploadChunk in the Rust server. */
export type WsUploadChunk = {
  /** Random upload ID. */
  id: number;
  name: string;
  /** Total file size in bytes. */
  size: number;
  /** Byte position of this chunk. */
  pos: number;
  /** Encryption offset base: data is encrypted at offset `encBase + pos`. */
  encBase: bigint;
  /** Encrypted bytes. */
  data: Uint8Array;
};

/** An item in the command-palette search list. */
export type SearchItem = {
  type: "terminal";
  id: number;
  label: string;
  sublabel: string;
  /** Optional description shown below the label and included in search. */
  description?: string;
  x: number;
  y: number;
};
