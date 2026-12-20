// Generic debug adapter interface.
//
// Implementations live alongside:
//   • DapAdapter — talks to a remote CDP↔DAP bridge over a DebugChannel.
//   • Engine262BrowserAdapter — executes user code in a browser sandbox.
//   • Any custom adapter (test doubles, Electron IPC, etc.) that satisfies
//     the `DebugAdapter` interface.

export type DebugState = 'idle' | 'running' | 'paused' | 'terminated' | 'error'

export interface SourceLocation {
  file: string
  line: number
  column: number
}

export type BreakpointKind = 'simple' | 'conditional' | 'logpoint' | 'hitcount'

export interface BreakpointRequest {
  file: string
  line: number
  column?: number
  /** Defaults to 'simple'. Adapters that can't honor a given kind should still accept and verify the breakpoint. */
  type?: BreakpointKind
  /** For type='conditional' — pause only when the expression is truthy. */
  condition?: string
  /** For type='logpoint' — template rendered to console with `{expr}` interpolation; breakpoint does not pause execution. */
  message?: string
  /** For type='hitcount' — hit-count expression like "5", "=5", ">5", ">=5", or "%5". */
  hitCondition?: string
}

export interface AdapterBreakpoint extends BreakpointRequest {
  id: string
  verified: boolean
}

export interface Frame {
  id: string
  name: string
  location: SourceLocation
}

export interface Scope {
  name: string
  kind: 'local' | 'closure' | 'global' | 'block' | 'module'
  ref: string
}

export interface Variable {
  name: string
  value: string
  type: string
  ref?: string
}

export interface EvaluateResult {
  value: string
  type: string
  error?: string
  /** If the value is an object/array, a ref the UI can pass to `getProperties()` to lazy-load children. */
  variablesRef?: string
}

export interface PropertyVariable {
  name: string
  value: string
  type: string
  /** Present when this property is itself an object/array. */
  variablesRef?: string
}

export interface ConsoleMessage {
  level: 'log' | 'info' | 'warn' | 'error'
  text: string
}

export interface PauseInfo {
  reason: 'breakpoint' | 'step' | 'entry' | 'exception' | 'pause'
  location: SourceLocation
  topFrameId: string
}

export type AdapterEvent =
  | { type: 'paused'; info: PauseInfo }
  | { type: 'resumed' }
  | { type: 'terminated'; error?: string }
  | { type: 'console'; msg: ConsoleMessage }

// ── Transport abstraction (for remote-session adapters) ──────
//
// Adapters that talk to an out-of-process debugger (e.g. `DapAdapter`) need
// to (1) open a session to a named target, (2) exchange request/response
// frames over a duplex stream, and (3) tear the session down. The concrete
// wire format (HTTP + Socket.IO, stdio JSON-RPC, WebSocket, …) is injected
// via these interfaces so the adapter itself stays transport-agnostic and
// framework-free.

/** Duplex event channel used while a debug session is live. */
export interface DebugChannel {
  /** Subscribe to a server-pushed event. Returns an unsubscribe function. */
  on<T = unknown>(event: string, handler: (data: T) => void): () => void
  /**
   * Send a client→server event. If `ack` is provided, it is invoked once
   * with the server's reply (for request/response style RPCs); otherwise
   * the event is fire-and-forget.
   */
  emit(event: string, payload?: unknown, ack?: (res: unknown) => void): void
  /** Close the underlying stream. */
  close(): void
}

/** Lifecycle layer that produces a `DebugChannel` for a given target. */
export interface DebugTransport {
  /** Attach to the named target and return an open channel. */
  attach(target: string, opts?: { restart?: boolean }): Promise<DebugChannel>
  /** Best-effort teardown; callers should also `close()` the channel. */
  detach(target: string): Promise<void>
}

export interface DebugAdapter {
  load(file: string, source: string): Promise<void>
  run(): Promise<void>
  detach(): Promise<void>

  setBreakpoints(file: string, bps: BreakpointRequest[]): Promise<AdapterBreakpoint[]>

  continue(): void
  pause(): void
  stepOver(): void
  stepInto(): void
  stepOut(): void

  stackTrace(): Frame[]
  scopes(frameId: string): Scope[]
  variables(scopeRef: string): Variable[]
  evaluate(expr: string, frameId?: string): Promise<EvaluateResult>
  /** Lazy-load children of an object/array returned from `evaluate` or `variables`. */
  getProperties(variablesRef: string): Promise<PropertyVariable[]>

  on(cb: (ev: AdapterEvent) => void): () => void

  /**
   * Optional: adapters that run user code in-process (e.g. Engine262) can
   * accept a runtime argument value passed to the wrapped main function.
   * Remote-attach adapters ignore this — the target process already has its
   * own argv/env.
   */
  setRuntimeArgs?(args: unknown): void
}
