// Engine262-based in-browser debug adapter.
// Executes user code in a sandboxed realm via @casual-simulation/js-interpreter.
// The interpreter's generator yields at every breakpoint; we pump it in async
// ticks so the UI remains responsive.

import { Interpreter, traverse } from '@casual-simulation/js-interpreter'
import type {
  Breakpoint as InterpreterBp,
  ConstructedFunction,
  InterpreterStop,
  PossibleBreakpointLocation,
} from '@casual-simulation/js-interpreter'
import { EVAL_YIELD, setSurroundingAgent, EnsureCompletion } from '@casual-simulation/engine262'
import type { SourceTextModuleRecord } from '@casual-simulation/engine262'
import { transform } from 'sucrase'
import { TraceMap, originalPositionFor, generatedPositionFor } from '@jridgewell/trace-mapping'
import type {
  AdapterEvent,
  AdapterBreakpoint,
  BreakpointRequest,
  ConsoleMessage,
  DebugAdapter,
  EvaluateResult,
  Frame,
  PauseInfo,
  PropertyVariable,
  Scope,
  Variable,
} from './adapter'

type StepMode = 'none' | 'over' | 'in' | 'out'

/** PossibleBreakpointLocation extended with the AST node type for state selection. */
interface BpLocation extends PossibleBreakpointLocation {
  nodeType?: string
}

const MAIN_NAME = '__userMain__'
const ARGS_PARAM = 'args'

// The interpreter's built-in POSSIBLE_BREAKPOINT_LOCATIONS only covers a small
// set of node types (CallExpression, AssignmentExpression, IfStatement, …).
// Loop and block constructs are missing, which means breakpoints on `for`,
// `while`, `if`-body, etc. never fire.  We patch the Interpreter prototype so
// _handleBreakpoints checks ALL node types — built-in + extended.
const ALL_BP_LOCATIONS: Record<string, ('before' | 'after')[]> = {
  // Built-in (from interpreter source)
  CallExpression: ['before', 'after'],
  AssignmentExpression: ['before', 'after'],
  LexicalDeclaration: ['after'],
  VariableStatement: ['after'],
  IfStatement: ['before'],
  SwitchStatement: ['before'],
  ReturnStatement: ['before', 'after'],
  AdditiveExpression: ['before', 'after'],
  MultiplicativeExpression: ['before', 'after'],
  BitwiseANDExpression: ['before', 'after'],
  BitwiseORExpression: ['before', 'after'],
  BitwiseXORExpression: ['before', 'after'],
  // Extended — loops, blocks, control flow, declarations
  FunctionDeclaration: ['before'],
  ForStatement: ['before'],
  ForInStatement: ['before'],
  ForOfStatement: ['before'],
  WhileStatement: ['before'],
  DoWhileStatement: ['before'],
  ExpressionStatement: ['before', 'after'],
  Block: ['before'],
  EmptyStatement: ['before'],
  BreakStatement: ['before'],
  ContinueStatement: ['before'],
  ThrowStatement: ['before', 'after'],
  TryStatement: ['before'],
  WithStatement: ['before'],
  LabeledStatement: ['before'],
}

let _interpreterPatched = false

function patchInterpreter(): void {
  if (_interpreterPatched) return
  _interpreterPatched = true

  const orig = Interpreter.prototype as any

  // Override _handleBreakpoints to recognise additional AST node types.
  // Delegates to the original handler for built-in types, and handles
  // EXTENDED_BP_LOCATIONS types ourselves.
  //
  // Deduplication: multiple AST nodes at the same location (e.g.
  // ExpressionStatement + CallExpression) match the same breakpoint.
  // We track which breakpoint IDs have been yielded and skip duplicates.
  // The set is cleared when the adapter signals a new step/continue
  // via the interpreter's `_bpDedupClear` flag.
  orig._handleBreakpoints = function* (this: any, generator: any) {
    const yieldedIds = new Set<string>()
    // Track the source location of the last yield so dedup resets only when
    // execution genuinely moves to a different location.  Using a flag
    // (_bpDedupClear) to clear dedup on continue/step was wrong: the very
    // next generator step is often a sibling AST node at the *same* location
    // (e.g. ExpressionStatement → CallExpression both at line 5 col 2), which
    // would immediately re-fire the breakpoint.
    let lastYieldedLine = -1
    let lastYieldedCol = -1
    while (true) {
      setSurroundingAgent(this.agent)
      const { done, value } = generator.next()
      if (done) return value
      if (!this.debugging) continue
      if (!(EVAL_YIELD in value)) continue

      const step = value
      const stepLine = step.node.location?.start.line ?? -1
      const stepCol  = step.node.location?.start.column ?? -1

      // When execution moves to a new source location, reset per-location
      // dedup so breakpoints there can fire again (handles loops correctly).
      if (stepLine !== lastYieldedLine || stepCol !== lastYieldedCol) {
        yieldedIds.clear()
      }

      this.lastEvalLine = stepLine >= 0 ? stepLine : this.lastEvalLine
      const states = ALL_BP_LOCATIONS[step.node.type]
      if (!states || !states.includes(step.evaluationState)) continue

      const module = this.agent.runningExecutionContext.ScriptOrModule
      const breakpoint = this._breakpoints.find((b: any) => {
        // 非模块模式没有 ScriptOrModule：job queue 里的上下文带的是 Value.null
        // 哨兵而不是 JS null，按模块比较会让 await 之后的断点全部失效。
        if (b.disabled) return false
        if (this.files && b.func.module !== module) return false
        return (
          b.lineNumber === stepLine &&
          b.columnNumber === stepCol
        )
      })
      if (!breakpoint || !breakpoint.states.includes(step.evaluationState)) continue

      // Skip if this breakpoint was already yielded at this location
      // (e.g. ExpressionStatement and CallExpression share the same position).
      if (yieldedIds.has(breakpoint.id)) continue
      yieldedIds.add(breakpoint.id)
      lastYieldedLine = stepLine
      lastYieldedCol  = stepCol

      if (step.evaluationState === 'before') {
        yield { state: 'before', breakpoint, node: step.node, stack: [...this.agent.executionContextStack] }
      } else {
        yield { state: 'after', result: EnsureCompletion(step.result), breakpoint, node: step.node, stack: [...this.agent.executionContextStack] }
      }
    }
  } as any

  // Also patch listPossibleBreakpoints to include extended node types.
  const origList = orig.listPossibleBreakpoints
  orig.listPossibleBreakpoints = function (this: any, code: any) {
    const locations = origList.call(this, code)
    // Add locations for extended node types by traversing the AST.
    for (const visited of traverse(code)) {
      const node = visited.node
      const states = ALL_BP_LOCATIONS[node.type]
      if (states && node.location) {
        locations.push({
          lineNumber: node.location.start.line,
          columnNumber: node.location.start.column,
          possibleStates: states,
          nodeType: node.type,
        })
      }
    }
    return locations
  } as any
}
// When `wrapAsync: true`, we wrap the user's source twice to enable top-level
// `await` and a runtime `args` binding:
//
//   // line 1: export function __userMain__(args) {
//   // line 2:   (async () => {
//   // line 3:     <user code line 1>
//   // ...
//   // line N+2:   })()
//   // line N+3: }
//
// So every user-code line N appears at line N+2 inside the module AST, hence
// WRAPPED_LINE_OFFSET = 2. When `wrapAsync: false` (the default) the user
// source is executed as-is — no top-level await, no `args` param — and the
// runtime offset is 0.
const WRAPPED_LINE_OFFSET = 2
const ASYNC_WRAP_OPEN = '(async () => {'
const ASYNC_WRAP_CLOSE = '})()'

export interface Engine262BrowserAdapterOptions {
  /**
   * When true, the user's source is wrapped in `function __userMain__(args) { (async () => { … })() }`
   * before being fed to the interpreter. This enables top-level `await` and
   * exposes the value passed to `setRuntimeArgs()` as an `args` parameter.
   *
   * Defaults to **false** — the source runs as a plain function body with no
   * implicit async IIFE. Turn it on when the host wants top-level `await` /
   * args support (e.g. the debug Playground).
   */
  wrapAsync?: boolean
  /**
   * Extra host globals injected into the sandbox realm (in addition to the
   * built-in `console`). Use to supply runtime libraries such as `dayjs`:
   * `{ dayjs }`. Values are added via `interpreter.addGlobalProperties`.
   */
  globals?: Record<string, unknown>
}

export class Engine262BrowserAdapter implements DebugAdapter {
  private interpreter: Interpreter | null = null
  private func: ConstructedFunction | null = null
  private iterator: Generator<InterpreterStop, unknown, unknown> | null = null
  private file = 'user.js'
  private source = ''
  private wrapAsync: boolean
  private globals: Record<string, unknown>
  private lineOffset = 0
  private listeners = new Set<(ev: AdapterEvent) => void>()
  private userBreakpoints = new Map<string, BreakpointRequest & { id: string }>()
  private interpreterBps: InterpreterBp[] = []
  private possibleLocations: BpLocation[] = []
  // Hit-count bookkeeping for 'hitcount' breakpoints.
  private bpHitConditions = new Map<string, HitCondition>()
  private bpCurrentHits = new Map<string, number>()
  private currentStop: InterpreterStop | null = null
  private stepMode: StepMode = 'none'
  private stepOutDepth = 0
  private stepOverDepth = 0
  private pauseRequested = false
  private bpCounter = 1
  private tempBpIds: string[] = []
  // Value to pass as the `args` parameter of the wrapped main function.
  // Set via setRuntimeArgs() before run(); defaults to undefined.
  private runtimeArgs: unknown = undefined
  // Tracks whether we're currently pumping the user generator (false means
  // we've moved on to the job queue for async continuations).
  private pumpPhase: 'main' | 'jobs' = 'main'
  /** 宿主侧还有未完成的异步任务（例如 sleep 的定时器）时返回其数量。 */
  hostPendingTasks: () => number = () => 0

  /** 最近一次求值的源码行（模块行号）；报错时用来定位出错行。 */
  private lastEvalLine: number | null = null

  /** 出错定位用：最近一次执行到的模块行号。 */
  currentLine(): number | null {
    return this.lastEvalLine
  }

  /** 正在执行宿主注入语句（如 resolve 一个 Promise）：期间不响应断点。 */
  private inHostStatement = false

  /**
   * 在解释器内部执行一句代码（宿主定时器恢复 Promise 用）。
   * 这样 resolve 发生在引擎的执行上下文里，任务会进对的 job queue。
   */
  runRealmStatement(statement: string): void {
    if (!this.interpreter) return
    try {
      setSurroundingAgent(this.interpreter.agent)
      const fn = this.interpreter.createFunction('__kdHostStatement__', statement)
      // 标记为 main：这句话跑完后会自动切到 job queue，把 await 的续跑执行掉。
      this.pumpPhase = 'main'
      this.inHostStatement = true
      this.iterator = this.interpreter.callFunction(fn)
      this.pumpAsync()
    } catch (error) {
      console.warn('[voxline] runRealmStatement failed', error)
    }
  }

  /** 在解释器 agent 上下文里执行宿主回调（Promise resolve 必须在其中）。 */
  invokeHostCallback(callback: () => void): void {
    if (!this.interpreter) {
      callback()
      return
    }
    setSurroundingAgent(this.interpreter.agent)
    callback()
  }

  /** 宿主异步任务结束后手动续跑 job queue（例如 sleep 的定时器回调）。 */
  resumeAfterHostTask(): void {
    if (!this.interpreter) return
    // job queue 生成器必须在 agent 上下文里创建与驱动。
    setSurroundingAgent(this.interpreter.agent)
    this.pumpPhase = 'jobs'
    this.iterator = this.interpreter.runJobQueue()
    this.pumpAsync()
  }

  // Object values are looked up through a ref → value map so the UI can
  // request their children lazily. Cleared whenever the interpreter resumes
  // or terminates (refs are only valid while paused at a single stop).
  private objectRefs = new Map<string, unknown>()
  private objectRefCounter = 1
  // Module mode fields — set by loadFiles(), cleared by load().
  private files: Map<string, string> | null = null
  private entryFile = ''
  // Per-file module records for cross-file breakpoint support.
  private moduleByFile = new Map<string, SourceTextModuleRecord>()
  private moduleByRecord = new Map<SourceTextModuleRecord, string>()
  // Per-file breakpoint tracking — breakpoints are scoped to files so
  // setBreakpoints(file) only clears/replaces breakpoints for that file.
  private fileBreakpoints = new Map<string, Map<string, BreakpointRequest & { id: string }>>()
  private filePossibleLocations = new Map<string, BpLocation[]>()
  // Source maps for TypeScript files: original .ts path → TraceMap
  private sourceMaps = new Map<string, TraceMap>()

  constructor(opts: Engine262BrowserAdapterOptions = {}) {
    this.wrapAsync = !!opts.wrapAsync
    this.globals = opts.globals ?? {}
    this.lineOffset = this.wrapAsync ? WRAPPED_LINE_OFFSET : 0
  }

  // ── Lifecycle ────────────────────────────────────────────────

  async load(file: string, source: string): Promise<void> {
    this.file = file
    this.source = source
    this.files = null
    this.entryFile = ''
    this.resetInterpreter()
  }

  /**
   * Load multiple files as ES modules with import/export support.
   * The entry file is executed; imported specifiers are resolved against
   * the file map. Only `.js` files should be included — engine262 does
   * not parse TypeScript.
   */
  async loadFiles(files: Record<string, string>, entryFile: string): Promise<void> {
    // Transpile TypeScript files to JavaScript, keeping a source map for each.
    const jsFiles: Record<string, string> = {}
    // Map from JS key back to original TS key (e.g. "/src/main.js" → "/src/main.ts")
    const jsToTs = new Map<string, string>()
    const pendingMaps = new Map<string, string>() // jsKey → raw source map JSON
    for (const [path, src] of Object.entries(files)) {
      if (path.endsWith('.ts') || path.endsWith('.tsx')) {
        const jsPath = path.replace(/\.tsx?$/, '.js')
        const result = transform(src, {
          transforms: ['typescript'],
          sourceMapOptions: { compiledFilename: jsPath },
          filePath: path,
        })
        jsFiles[jsPath] = result.code
        jsToTs.set(jsPath, path)
        if (result.sourceMap) pendingMaps.set(jsPath, JSON.stringify(result.sourceMap))
      } else {
        jsFiles[path] = src
      }
    }
    // Remap entry file if it was TypeScript
    const jsEntry = entryFile.replace(/\.tsx?$/, '.js')
    this.files = new Map(Object.entries(jsFiles))
    this.entryFile = jsEntry
    this.file = jsEntry
    this.source = jsFiles[jsEntry] ?? ''
    this.func = null
    // Store source maps (keyed by original TS path) BEFORE resetInterpreterForModules clears them
    // — actually reset first, then populate, since reset clears sourceMaps.
    this.resetInterpreterForModules()
    for (const [jsPath, mapJson] of pendingMaps) {
      const tsPath = jsToTs.get(jsPath)!
      this.sourceMaps.set(tsPath, new TraceMap(mapJson))
      this._jsToTs.set(jsPath, tsPath)
    }
  }

  /** Maps compiled .js paths back to their original .ts sources. */
  private _jsToTs = new Map<string, string>()

  /** Returns the JS path for a given file path (identity if already .js). */
  private _tsToJsPath(file: string): string {
    if (file.endsWith('.ts') || file.endsWith('.tsx')) return file.replace(/\.tsx?$/, '.js')
    return file
  }

  async run(): Promise<void> {
    if (!this.interpreter) throw new Error('load() first')
    if (this.files) {
      // Module mode — iterator was set by resetInterpreterForModules()
      if (!this.iterator) throw new Error('Module not loaded')
      this.stepMode = 'none'
      this.pumpPhase = 'main'
      this.pumpAsync()
    } else {
      // Function mode
      if (!this.func) throw new Error('load() first')
      this.iterator = this.interpreter.callFunction(this.func, this.runtimeArgs)
      this.stepMode = 'none'
      this.pumpPhase = 'main'
      this.pumpAsync()
    }
  }

  /**
   * Stash a value to be passed as the `args` parameter of the wrapped
   * async main function on the next run(). No-op once the session has
   * started — set it before run().
   */
  setRuntimeArgs(args: unknown): void {
    this.runtimeArgs = args
  }

  async detach(): Promise<void> {
    this.iterator = null
    this.currentStop = null
    this.objectRefs.clear()
    this.emit({ type: 'terminated' })
    this.runtimeArgs = undefined
    this.pumpPhase = 'main'
  }

  // ── Breakpoints ──────────────────────────────────────────────

  async setBreakpoints(file: string, bps: BreakpointRequest[]): Promise<AdapterBreakpoint[]> {
    // If the caller passes a .ts path, resolve to the compiled .js path.
    const jsFile = this._tsToJsPath(file)
    const isMapped = jsFile !== file

    if (!this.files && jsFile !== this.file) return []
    if (!this.interpreter) return []
    if (!this.files && !this.func) return []
    if (this.files && !this.files.has(jsFile)) return []

    // Clear existing breakpoints for THIS file only (per-file scoping).
    // We key fileBreakpoints by the original (possibly .ts) path the caller uses.
    const prev = this.fileBreakpoints.get(file)
    if (prev) {
      for (const { id } of prev.values()) {
        this.interpreter.removeBreakpointById(id)
        this.userBreakpoints.delete(id)
        const idx = this.interpreterBps.findIndex((b) => b.id === id)
        if (idx >= 0) this.interpreterBps.splice(idx, 1)
        this.bpHitConditions.delete(id)
        this.bpCurrentHits.delete(id)
      }
    }
    const fileBpMap = new Map<string, BreakpointRequest & { id: string }>()
    this.fileBreakpoints.set(file, fileBpMap)

    let bpModule: SourceTextModuleRecord | null = null
    let possibleLocs: BpLocation[] = []
    let lineOffset = this.lineOffset

    if (this.files) {
      bpModule = this.moduleByFile.get(jsFile) ?? null
      if (!bpModule) return []
      possibleLocs = this.filePossibleLocations.get(jsFile) ?? []
      lineOffset = 0
    } else {
      possibleLocs = this.possibleLocations
      lineOffset = this.lineOffset
    }

    // Source map for this TS file (if any).
    const traceMap = isMapped ? this.sourceMaps.get(file) ?? null : null

    const verified: AdapterBreakpoint[] = []
    for (const bp of bps) {
      // Map TS line → JS line when a source map is available.
      let requestedLine = bp.line + lineOffset
      let requestedCol = bp.column ?? 0
      if (traceMap) {
        const gen = generatedPositionFor(traceMap, { line: bp.line, column: requestedCol, source: file })
        if (gen.line != null) {
          requestedLine = gen.line + lineOffset
          requestedCol = gen.column ?? 0
        }
      }

      const loc = this._snapToPossibleLocationFor(requestedLine, requestedCol, possibleLocs)
      if (!loc) {
        verified.push({ ...bp, id: `bp-${this.bpCounter++}`, verified: false })
        continue
      }
      const id = `bp-${this.bpCounter++}`
      const CONTROL_FLOW_TYPES = new Set([
        'ForStatement', 'ForInStatement', 'ForOfStatement',
        'WhileStatement', 'DoWhileStatement',
        'IfStatement', 'SwitchStatement',
        'TryStatement', 'WithStatement', 'LabeledStatement',
      ])
      const states: ('before' | 'after')[] = loc.possibleStates.length > 0
        ? (CONTROL_FLOW_TYPES.has(loc.nodeType ?? '')
            ? [...loc.possibleStates]
            : [loc.possibleStates.includes('before') ? 'before' : loc.possibleStates[0]])
        : ['before']
      const bpFunc = this.func ?? { module: bpModule!, func: null as any, name: MAIN_NAME }
      const iBp: InterpreterBp = {
        id,
        func: bpFunc,
        lineNumber: loc.lineNumber,
        columnNumber: loc.columnNumber,
        states,
      }
      this.interpreter.setBreakpoint(iBp)
      this.interpreterBps.push(iBp)
      this.userBreakpoints.set(id, { ...bp, id })
      fileBpMap.set(id, { ...bp, id })
      if (bp.type === 'hitcount') {
        const hc = parseHitCondition(bp.hitCondition)
        if (hc) { this.bpHitConditions.set(id, hc); this.bpCurrentHits.set(id, 0) }
      }
      // Report back in TS coordinates (same as input).
      verified.push({
        ...bp,
        id,
        verified: true,
        line: bp.line,
        column: bp.column,
      })
    }
    return verified
  }

  // ── Control flow ─────────────────────────────────────────────

  continue(): void {
    this.stepMode = 'none'
    this.clearTempBreakpoints()
    this.currentStop = null
    this.objectRefs.clear()
    this.emit({ type: 'resumed' })
    this.pumpAsync()
  }

  pause(): void {
    this.pauseRequested = true
  }

  stepOver(): void {
    this.stepMode = 'over'
    this.stepOverDepth = this.currentStop ? this.currentStop.stack.length : 0
    this.setTempBreakpointsForStep()
    this.currentStop = null
    this.objectRefs.clear()
    this.emit({ type: 'resumed' })
    this.pumpAsync()
  }

  stepInto(): void {
    // Step-into: set temp BPs in ALL known files so execution stops at the
    // very next breakpointable node regardless of which file/function it lands in.
    this.stepMode = 'in'
    this.setTempBreakpointsForStepInto()
    this.currentStop = null
    this.objectRefs.clear()
    this.emit({ type: 'resumed' })
    this.pumpAsync()
  }

  stepOut(): void {
    // Step-out: record current stack depth, set temp BPs everywhere (so the
    // generator yields at each node), and in pumpAsync skip yields until the
    // stack becomes shallower (i.e. the callee has returned).
    this.stepMode = 'out'
    this.stepOutDepth = this.currentStop ? this.currentStop.stack.length : 0
    this.setTempBreakpointsForStepInto()
    this.currentStop = null
    this.objectRefs.clear()
    this.emit({ type: 'resumed' })
    this.pumpAsync()
  }

  // ── Introspection ────────────────────────────────────────────

  stackTrace(): Frame[] {
    const stop = this.currentStop
    if (!stop) return []
    // engine262 ExecutionContextStack: top is last. We filter to user frames
    // only — frames whose ScriptOrModule matches a known user module.
    const userModules = this.files
      ? new Set(this.moduleByFile.values())
      : new Set([this.func?.module].filter(Boolean))
    const frames: Frame[] = []
    for (let i = stop.stack.length - 1; i >= 0; i--) {
      const ctx = stop.stack[i]
      const ctxModule = ctx.ScriptOrModule as SourceTextModuleRecord | undefined
      if (!ctxModule || !userModules.has(ctxModule)) continue
      const name = this.functionNameFor(ctx)
      const location = i === stop.stack.length - 1
        ? this.nodeLocation(stop.node, ctxModule)
        : (() => {
            const file = this.moduleByRecord.get(ctxModule) ?? this.file
            return { file, line: 0, column: 0 }
          })()
      frames.push({ id: `frame-${i}`, name, location })
    }
    if (frames.length === 0) {
      const topModule = stop.stack[stop.stack.length - 1]?.ScriptOrModule as SourceTextModuleRecord | undefined
      frames.push({
        id: 'frame-0',
        name: MAIN_NAME,
        location: this.nodeLocation(stop.node, topModule),
      })
    }
    return frames
  }

  scopes(frameId: string): Scope[] {
    const stop = this.currentStop
    if (!stop) return []
    const idx = parseInt(frameId.replace('frame-', ''), 10)
    const ctx = stop.stack[idx] ?? stop.stack[stop.stack.length - 1]
    if (!ctx) return []
    const scopes: Scope[] = []
    let env = ctx.LexicalEnvironment as unknown as EnvLike
    let depth = 0
    while (env) {
      const kind = this.envKind(env)
      scopes.push({
        name: scopeName(kind, depth),
        kind,
        ref: `env-${idx}-${depth}`,
      })
      env = env.OuterEnv as unknown as EnvLike
      depth++
      if (depth > 12) break
    }
    return scopes
  }

  variables(scopeRef: string): Variable[] {
    const stop = this.currentStop
    if (!stop) return []
    const m = /^env-(\d+)-(\d+)$/.exec(scopeRef)
    if (!m) return []
    const frameIdx = parseInt(m[1], 10)
    const envDepth = parseInt(m[2], 10)
    const ctx = stop.stack[frameIdx] ?? stop.stack[stop.stack.length - 1]
    if (!ctx) return []
    let env = ctx.LexicalEnvironment as unknown as EnvLike
    for (let i = 0; i < envDepth && env; i++) env = env.OuterEnv as unknown as EnvLike
    if (!env) return []
    return this.readEnvBindings(env)
  }

  async evaluate(expr: string, frameId?: string): Promise<EvaluateResult> {
    if (!this.interpreter) return { value: '', type: 'undefined', error: 'not running' }
    if (this.currentStop) {
      const hit = this.lookupInFrame(expr.trim(), frameId)
      if (hit === undefined) return { value: '', type: 'undefined', error: 'not in scope' }
      return this.describeResult(hit)
    }
    try {
      const fn = this.interpreter.createFunction(
        `__eval_${this.bpCounter++}`,
        `return (${expr});`,
      )
      const gen = this.interpreter.callFunction(fn)
      let result: unknown
      // eslint-disable-next-line no-constant-condition
      while (true) {
        const step = gen.next(null)
        if (step.done) { result = step.value; break }
      }
      return this.describeResult(result)
    } catch (e) {
      return { value: '', type: 'error', error: (e as Error).message ?? String(e) }
    }
  }

  async getProperties(variablesRef: string): Promise<PropertyVariable[]> {
    const obj = this.objectRefs.get(variablesRef)
    if (obj === null || obj === undefined) return []
    const out: PropertyVariable[] = []
    if (Array.isArray(obj)) {
      for (let i = 0; i < obj.length; i++) {
        out.push(this.describeProperty(String(i), obj[i]))
      }
      out.push(this.describeProperty('length', obj.length))
      return out
    }
    if (typeof obj === 'object') {
      const keys = Object.keys(obj as Record<string, unknown>).sort()
      for (const k of keys) {
        try {
          out.push(this.describeProperty(k, (obj as Record<string, unknown>)[k]))
        } catch {
          out.push({ name: k, value: '<unreadable>', type: 'unknown' })
        }
      }
      return out
    }
    return out
  }

  private describeResult(v: unknown): EvaluateResult {
    const type = describeType(v)
    if (isExpandable(v)) {
      const ref = `obj-${this.objectRefCounter++}`
      this.objectRefs.set(ref, v)
      return { value: previewValue(v), type, variablesRef: ref }
    }
    return { value: formatValue(v), type }
  }

  private describeProperty(name: string, v: unknown): PropertyVariable {
    const type = describeType(v)
    if (isExpandable(v)) {
      const ref = `obj-${this.objectRefCounter++}`
      this.objectRefs.set(ref, v)
      return { name, value: previewValue(v), type, variablesRef: ref }
    }
    return { name, value: formatValue(v), type }
  }

  private lookupInFrame(path: string, frameId?: string): unknown {
    if (!/^[a-zA-Z_$][\w$]*(?:\.[a-zA-Z_$][\w$]*)*$/.test(path)) return undefined
    const stop = this.currentStop
    if (!stop) return undefined
    const parts = path.split('.')
    const head = parts[0]
    const idx = frameId
      ? parseInt(frameId.replace('frame-', ''), 10)
      : stop.stack.length - 1
    const ctx = stop.stack[idx] ?? stop.stack[stop.stack.length - 1]
    if (!ctx) return undefined

    // Walk the lexical env chain looking for a binding with `head`
    let env = ctx.LexicalEnvironment as unknown as EnvLike
    let root: unknown
    let found = false
    while (env && !found) {
      const declarative = (env as { DeclarativeRecord?: EnvLike }).DeclarativeRecord ?? env
      const bindings = (declarative as { bindings?: ValueMapLike }).bindings
      if (bindings && typeof bindings.entries === 'function') {
        for (const [key, slot] of bindings.entries()) {
          if (extractString(key) === head) {
            const s = slot as { value?: unknown } | null | undefined
            const v = s && 'value' in s && s.value !== undefined ? s.value : slot
            root = this.interpreter?.copyFromValue(v as ValueType)
            found = true
            break
          }
        }
      }
      env = env.OuterEnv as unknown as EnvLike
    }
    if (!found) return undefined

    // Walk dotted members
    let cur: unknown = root
    for (let i = 1; i < parts.length; i++) {
      if (cur === null || cur === undefined) return undefined
      try {
        cur = (cur as Record<string, unknown>)[parts[i]]
      } catch {
        return undefined
      }
    }
    return cur
  }

  on(cb: (ev: AdapterEvent) => void): () => void {
    this.listeners.add(cb)
    return () => this.listeners.delete(cb)
  }

  // ── Internals ────────────────────────────────────────────────

  private resetInterpreter() {
    patchInterpreter()
    this.interpreter = new Interpreter()
    this.userBreakpoints.clear()
    this.fileBreakpoints.clear()
    this.filePossibleLocations.clear()
    this.moduleByFile.clear()
    this.moduleByRecord.clear()
    this.interpreterBps = []
    this.tempBpIds = []
    this.bpHitConditions.clear()
    this.bpCurrentHits.clear()
    this.currentStop = null
    this.iterator = null
    this.stepMode = 'none'
    this.objectRefs.clear()
    this.installConsoleBridge()
    // If `wrapAsync` is on, wrap the user's source inside an async IIFE so
    // top-level `await` works. Structure: the outer function has one param
    // `args`, and its body is a single async IIFE that contains the user
    // code. The inner async scope sees `args` through closure capture —
    // user-code line N lands at module line N + WRAPPED_LINE_OFFSET.
    //
    // When `wrapAsync` is off (the default), the source is handed to
    // createFunction as-is: no `args` param, no top-level `await`, and no
    // line offset.
    const body = this.wrapAsync
      ? `${ASYNC_WRAP_OPEN}\n${this.source}\n${ASYNC_WRAP_CLOSE}`
      : this.source
    this.func = this.wrapAsync
      ? this.interpreter.createFunction(MAIN_NAME, body, ARGS_PARAM)
      : this.interpreter.createFunction(MAIN_NAME, body)
    // The module root AST is a `Module` node, whose visitor keys are not in
    // the interpreter's VISITOR_KEYS table — so `listPossibleBreakpoints(module.ECMAScriptCode)`
    // returns nothing. The actual user-code body lives on the function
    // ObjectValue's [[ECMAScriptCode]] slot (a `FunctionBody` node), which
    // the traversal does understand.
    const bodyNode = (this.func.func as unknown as { ECMAScriptCode?: unknown })
      .ECMAScriptCode
    if (!bodyNode) throw new Error('Could not locate user function body AST')
    this.possibleLocations = this.interpreter.listPossibleBreakpoints(
      bodyNode as Parameters<Interpreter['listPossibleBreakpoints']>[0],
    )
    if (this.possibleLocations.length === 0) {
      // eslint-disable-next-line no-console
      console.warn('[engine262Adapter] no breakable locations found — breakpoints will not hit')
    }
    this.interpreter.debugging = true
  }

  /**
   * Reset interpreter in ES module mode. Injects a resolveImportedModule
   * callback, parses + links the entry module, and wraps its Evaluate()
   * generator through _handleBreakpoints so breakpoints work.
   */
  private resetInterpreterForModules() {
    patchInterpreter()
    this.interpreter = new Interpreter()
    this.userBreakpoints.clear()
    this.fileBreakpoints.clear()
    this.filePossibleLocations.clear()
    this.moduleByFile.clear()
    this.moduleByRecord.clear()
    this.sourceMaps.clear()
    this._jsToTs.clear()
    this.interpreterBps = []
    this.tempBpIds = []
    this.bpHitConditions.clear()
    this.bpCurrentHits.clear()
    this.currentStop = null
    this.iterator = null
    this.stepMode = 'none'
    this.objectRefs.clear()
    this.lineOffset = 0
    this.installConsoleBridge()

    const files = this.files!
    const interpreter = this.interpreter

    // Inject module resolver into the realm so HostResolveImportedModule works
    const realm = interpreter.realm as any
    realm.HostDefined.resolveImportedModule = (
      referencingScriptOrModule: unknown,
      specifier: string,
    ) => {
      // Resolve relative specifier against the referencing module's path
      const referencingPath = (referencingScriptOrModule as { HostDefined?: { specifier?: string } })
        ?.HostDefined?.specifier ?? this.entryFile
      const resolved = resolvePath(referencingPath, specifier)
      const source = files.get(resolved)
      if (source === undefined) {
        throw new Error(`Module not found: "${specifier}" (resolved to "${resolved}")`)
      }
      const record = (interpreter.realm as any).createSourceTextModule(resolved, source)
      if ('Type' in record) {
        throw interpreter.copyFromValue((record as any).Value)
      }
      // Register per-file module mapping for cross-file breakpoints
      this.moduleByFile.set(resolved, record)
      this.moduleByRecord.set(record, resolved)
      // Collect possible breakpoint locations for this module
      const ecm = (record as unknown as { ECMAScriptCode?: unknown }).ECMAScriptCode
      if (ecm) {
        this.filePossibleLocations.set(resolved, this.collectModuleBreakpoints(ecm))
      }
      // Link recursively — Link() calls HostResolveImportedModule for each import
      const linkResult = record.Link()
      if (linkResult && typeof linkResult === 'object' && 'Type' in linkResult) {
        throw interpreter.copyFromValue((linkResult as any).Value)
      }
      return record
    }

    // Parse and link the entry module
    const entrySource = files.get(this.entryFile)
    if (entrySource === undefined) throw new Error(`Entry file not found: ${this.entryFile}`)
    const entryRecord = (interpreter.realm as any).createSourceTextModule(this.entryFile, entrySource)
    if ('Type' in entryRecord) {
      throw interpreter.copyFromValue((entryRecord as any).Value)
    }
    // Register entry module mapping
    this.moduleByFile.set(this.entryFile, entryRecord)
    this.moduleByRecord.set(entryRecord, this.entryFile)
    const linkResult = entryRecord.Link()
    if (linkResult && typeof linkResult === 'object' && 'Type' in linkResult) {
      throw interpreter.copyFromValue((linkResult as any).Value)
    }
    // entryRecord is the root module; all modules are already in moduleByFile

    // Extract breakpoint locations from the entry module's AST.
    // The module's ECMAScriptCode is a `Module` node whose type is NOT in
    // the interpreter's VISITOR_KEYS table, so listPossibleBreakpoints()
    // returns nothing for it. We traverse the AST manually instead.
    const ecmaScriptCode = (entryRecord as unknown as { ECMAScriptCode?: unknown }).ECMAScriptCode
    if (ecmaScriptCode) {
      this.possibleLocations = this.collectModuleBreakpoints(ecmaScriptCode)
      this.filePossibleLocations.set(this.entryFile, this.possibleLocations)
    }
    if (this.possibleLocations.length === 0) {
      console.warn('[engine262Adapter] no breakable locations found — breakpoints will not hit')
    }

    // Create the evaluation generator wrapped with breakpoint handling.
    // entryRecord.Evaluate() is a generator that yields at each AST node.
    // The patched _handleBreakpoints intercepts yields and checks breakpoints.
    const evalGen = entryRecord.Evaluate()
    this.iterator = (interpreter as any)._handleBreakpoints(evalGen)
    interpreter.debugging = true
  }

  /**
   * Collect breakpoint locations from a module AST.
   * The `Module` and `ModuleBody` node types are not in VISITOR_KEYS, so
   * neither `listPossibleBreakpoints` nor `traverse` can handle them.
   * We manually walk ModuleBody → ModuleItemList, then use the patched
   * `listPossibleBreakpoints` (which DOES traverse child nodes) on each
   * statement-level item.
   */
  private collectModuleBreakpoints(ast: unknown): BpLocation[] {
    const locations: BpLocation[] = []
    const seen = new Set<string>()
    const add = (loc: BpLocation) => {
      const key = `${loc.lineNumber}:${loc.columnNumber}`
      if (seen.has(key)) return
      seen.add(key)
      locations.push(loc)
    }

    // Navigate: Module → ModuleBody → ModuleItemList
    const moduleNode = ast as { ModuleBody?: unknown; Body?: unknown }
    const body = (moduleNode.ModuleBody ?? moduleNode.Body) as { ModuleItemList?: unknown[] }
    if (!body?.ModuleItemList) {
      console.warn('[engine262Adapter] No ModuleBody/ModuleItemList found in AST')
      return locations
    }

    const collectFromNode = (n: unknown) => {
      try {
        const sub = this.interpreter!.listPossibleBreakpoints(
          n as Parameters<Interpreter['listPossibleBreakpoints']>[0],
        ) as BpLocation[]
        for (const loc of sub) add(loc)
      } catch { /* skip unparseable items */ }
    }

    for (const item of body.ModuleItemList) {
      const node = item as Record<string, unknown>

      collectFromNode(item)

      // ExportDeclaration wraps the actual declaration but is not in
      // VISITOR_KEYS, so listPossibleBreakpoints returns nothing for the
      // wrapper itself. Unwrap one level to reach the inner declaration so
      // breakpoints inside exported functions/classes are discovered.
      if (node.type === 'ExportDeclaration') {
        for (const key of ['Declaration', 'HoistableDeclaration', 'ClassDeclaration', 'VariableStatement', 'AssignmentExpression']) {
          if (node[key] && typeof node[key] === 'object') {
            collectFromNode(node[key])
          }
        }
      }

      // Also add the item itself if it's a recognized breakpoint node
      if (node.type && node.location) {
        const loc = node.location as { start: { line: number; column: number } }
        const states = ALL_BP_LOCATIONS[node.type as string]
        if (states) {
          add({
            lineNumber: loc.start.line,
            columnNumber: loc.start.column,
            possibleStates: [...states] as PossibleBreakpointLocation['possibleStates'],
            nodeType: node.type as string,
          })
        }
      }
    }
    return locations
  }

  private installConsoleBridge() {
    if (!this.interpreter) return
    const push = (level: ConsoleMessage['level']) => (...args: unknown[]) => {
      const text = args.map(formatValue).join(' ')
      this.emit({ type: 'console', msg: { level, text } })
    }
    const host = {
      log: push('log'),
      info: push('info'),
      warn: push('warn'),
      error: push('error'),
    }
    const map = new Map<string, unknown>([['console', host]])
    for (const [k, v] of Object.entries(this.globals)) {
      map.set(k, v)
    }
    this.interpreter.addGlobalProperties(map)
  }

  private emit(ev: AdapterEvent) {
    this.listeners.forEach((cb) => cb(ev))
  }

  // Pump the generator asynchronously so we don't block the UI.
  // Each macrotask runs a batch of steps to limit latency.
  private pumpAsync() {
    if (!this.iterator) return
    const BATCH = 500
    setTimeout(() => {
      // 已经停在断点上：之前排队的 pump 定时器不能再往下跑，否则会“打印了暂停
      // 却继续执行”，看起来像断点被跳过。
      if (!this.iterator || this.currentStop) return
      let steps = 0
      try {
        while (steps++ < BATCH) {
          if (this.pauseRequested) {
            this.pauseRequested = false
            // We can't pause between engine262 atomic ops, but we can stop on
            // the next yielded breakpoint by short-circuiting the loop.
            this.pumpAsync()
            return
          }
          const continuation = null
          if (this.interpreter) setSurroundingAgent(this.interpreter.agent)
          const next = this.iterator.next(continuation)
          if (next.done) {
            if (this.hostPendingTasks() > 0 && this.interpreter) {
              // 还有宿主定时器/异步调用在跑：停在这里等它回调（resumeAfterHostTask），
              // 不要空转 job queue。
              this.iterator = null
              return
            }
            if (this.pumpPhase === 'main' && this.interpreter) {
              // The async IIFE inside __userMain__ suspended on `await` and
              // returned a pending promise. Drain the job queue so
              // continuations after each await actually run (and can hit
              // breakpoints on lines past the first await).
              this.pumpPhase = 'jobs'
              this.inHostStatement = false
              this.iterator = this.interpreter.runJobQueue()
              continue
            }
            this.emit({ type: 'terminated' })
            this.iterator = null
            return
          }
          if (this.inHostStatement) continue
          const stop = next.value
          const bpId = stop.breakpoint?.id
          const isTemp = this.tempBpIds.includes(bpId)
          if (isTemp && this.stepMode === 'out') {
            // Step-out: only pause once stack is shallower than when stepOut was called.
            if (stop.stack.length >= this.stepOutDepth) continue
            this.clearTempBreakpoints()
            this.stepMode = 'none'
          } else if (isTemp && this.stepMode === 'over') {
            // Step-over: skip yields inside called functions (stack deeper than origin).
            if (stop.stack.length > this.stepOverDepth) continue
            this.clearTempBreakpoints()
            this.stepMode = 'none'
          } else if (isTemp) {
            // step-into: stop at next yield regardless of depth.
            this.clearTempBreakpoints()
            this.stepMode = 'none'
          } else {
            // 用户断点优先于单步：单步过程中命中断点也要停下来。
            const user = this.userBreakpoints.get(bpId)
            if (!user) continue
            if (user && user.type && user.type !== 'simple') {
              // Set currentStop transiently so evaluate() can use frame scope
              this.currentStop = stop
              const shouldPause = this.shouldPauseForUserBp(user)
              if (!shouldPause) {
                this.currentStop = null
                this.objectRefs.clear()
                continue
              }
              // Fall through to pause as usual
            }
            this.clearTempBreakpoints()
            this.stepMode = 'none'
          }
          this.currentStop = stop
          this.objectRefs.clear()
          const topModule = stop.stack[stop.stack.length - 1]?.ScriptOrModule as SourceTextModuleRecord | undefined
          const info: PauseInfo = {
            reason: isTemp ? 'step' : 'breakpoint',
            location: this.nodeLocation(stop.node, topModule),
            topFrameId: `frame-${stop.stack.length - 1}`,
          }
          this.emit({ type: 'paused', info })
          return
        }
        // Budget exhausted — yield to browser
        this.pumpAsync()
      } catch (e) {
        // 抛错时执行上下文可能已被展开，尽量从最近的调用点补一个行号。
        const callSite = (this.interpreter as unknown as {
          agent?: { runningExecutionContext?: { callSite?: { lastNode?: { location?: { start?: { line?: number } } } } } };
        })?.agent?.runningExecutionContext?.callSite;
        const nodeLine = callSite?.lastNode?.location?.start?.line;
        if (typeof nodeLine === 'number' && nodeLine > 0) this.lastEvalLine = nodeLine;
        this.emit({ type: 'terminated', error: (e as Error).message ?? String(e) })
        this.iterator = null
      }
    }, 0)
  }

  private _snapToPossibleLocationFor(
    line: number,
    column: number,
    locations: BpLocation[],
  ): BpLocation | null {
    // Prefer exact line match; within the line prefer column >= requested,
    // falling back to the first location on that line.
    //
    // When multiple breakable nodes exist on the same line (e.g.
    // ExpressionStatement at col 0 and CallExpression at col 2), prefer
    // the **last** (innermost) one.  The engine yields at inner nodes
    // (CallExpression, AssignmentExpression, …) but not always at outer
    // wrappers (ExpressionStatement, ForStatement header).  Picking the
    // last ensures the breakpoint column matches where the engine actually
    // yields.
    const sameLine = locations.filter((l) => l.lineNumber === line)
    if (sameLine.length === 0) return null
    const afterCol = sameLine.filter((l) => l.columnNumber >= column)
    if (afterCol.length > 0) return afterCol[afterCol.length - 1]
    return sameLine[sameLine.length - 1]
  }

  private setTempBreakpointsForStep() {
    if (!this.interpreter || !this.currentStop) return

    const curLine = this.currentStop.node.location.start.line
    const curCol = this.currentStop.node.location.start.column

    // Collect (file → module, possibleLocs) pairs for every loaded file,
    // same as step-into.  We need ALL files because when stepping over the
    // last statement of a callee the next yield is in the caller's file.
    type Target = {
      stepFunc: ConstructedFunction | { module: SourceTextModuleRecord; func: null; name: string }
      locs: BpLocation[]
      isCurrent: boolean
    }
    const targets: Target[] = []

    if (this.files) {
      const ctx = this.currentStop.stack[this.currentStop.stack.length - 1]
      const curModule = ctx?.ScriptOrModule as SourceTextModuleRecord | undefined
      for (const [file, module] of this.moduleByFile) {
        targets.push({
          stepFunc: { module, func: null as any, name: MAIN_NAME },
          locs: this.filePossibleLocations.get(file) ?? [],
          isCurrent: module === curModule,
        })
      }
    } else {
      if (!this.func) return
      targets.push({ stepFunc: this.func, locs: this.possibleLocations, isCurrent: true })
    }

    for (const { stepFunc, locs, isCurrent } of targets) {
      const seenPositions = new Set<string>()
      for (const loc of locs) {
        // Current file: skip everything on the current line up to curCol so we
        // don't re-stop at a sibling AST node on the same line.
        if (isCurrent && loc.lineNumber === curLine && loc.columnNumber <= curCol) continue
        const state = loc.possibleStates.includes('before') ? 'before' : (loc.possibleStates[0] ?? 'before')
        const key = `${loc.lineNumber}:${loc.columnNumber}:${state}`
        if (seenPositions.has(key)) continue
        seenPositions.add(key)
        const id = `temp-${this.bpCounter++}`
        const iBp: InterpreterBp = {
          id,
          func: stepFunc as any,
          lineNumber: loc.lineNumber,
          columnNumber: loc.columnNumber,
          states: [state],
        }
        this.interpreter.setBreakpoint(iBp)
        this.tempBpIds.push(id)
      }
    }
  }

  /**
   * Step-into: set temp breakpoints across ALL known files so execution stops
   * at the very next breakpointable node, including inside called functions.
   */
  private setTempBreakpointsForStepInto() {
    if (!this.interpreter || !this.currentStop) return

    const curLine = this.currentStop.node.location.start.line

    // Collect (file → module, possibleLocs) pairs for every loaded file.
    const targets: Array<{
      stepFunc: ConstructedFunction | { module: SourceTextModuleRecord; func: null; name: string }
      locs: BpLocation[]
      isCurrent: boolean
    }> = []

    if (this.files) {
      const ctx = this.currentStop.stack[this.currentStop.stack.length - 1]
      const curModule = ctx?.ScriptOrModule as SourceTextModuleRecord | undefined
      for (const [file, module] of this.moduleByFile) {
        targets.push({
          stepFunc: { module, func: null as any, name: MAIN_NAME },
          locs: this.filePossibleLocations.get(file) ?? [],
          isCurrent: module === curModule,
        })
      }
    } else {
      if (!this.func) return
      targets.push({ stepFunc: this.func, locs: this.possibleLocations, isCurrent: true })
    }

    for (const { stepFunc, locs, isCurrent } of targets) {
      const seenPositions = new Set<string>()
      for (const loc of locs) {
        // For the current file/module, skip the entire current line so we
        // don't immediately re-stop at another AST node on the same line.
        if (isCurrent && loc.lineNumber === curLine) continue

        const state = loc.possibleStates.includes('before') ? 'before' : (loc.possibleStates[0] ?? 'before')

        // Cover every (line, col, state) so the engine's actual yield position
        // matches a temp BP regardless of AST node type or nesting order.
        const posKey = `${loc.lineNumber}:${loc.columnNumber}:${state}`
        if (seenPositions.has(posKey)) continue
        seenPositions.add(posKey)

        const id = `temp-${this.bpCounter++}`
        const iBp: InterpreterBp = {
          id,
          func: stepFunc as any,
          lineNumber: loc.lineNumber,
          columnNumber: loc.columnNumber,
          states: [state],
        }
        this.interpreter.setBreakpoint(iBp)
        this.tempBpIds.push(id)
      }
    }
  }

  /**
   * Evaluate a full JS expression (e.g. `x > 5`, `arr.length === 0`) in the
   * copied to native host values and shadowed into a `new Function` scope.
   * Any throw or reference error is treated as "do not pause".
   */
  private evaluateCondition(expr: string): unknown {
    const stop = this.currentStop
    if (!stop || !this.interpreter) return undefined
    const ctx = stop.stack[stop.stack.length - 1]
    if (!ctx) return undefined
    const scope: Record<string, unknown> = {}
    let env = ctx.LexicalEnvironment as unknown as EnvLike
    let depth = 0
    while (env && depth < 12) {
      const declarative = (env as { DeclarativeRecord?: EnvLike }).DeclarativeRecord ?? env
      const bindings = (declarative as { bindings?: ValueMapLike }).bindings
      if (bindings && typeof bindings.entries === 'function') {
        for (const [key, slot] of bindings.entries()) {
          const name = extractString(key)
          if (!name || name.startsWith('__') || name in scope) continue
          try {
            const s = slot as { value?: unknown } | null | undefined
            const raw = s && 'value' in s && s.value !== undefined ? s.value : slot
            scope[name] = this.interpreter.copyFromValue(raw as ValueType)
          } catch { /* ignore unreadable bindings */ }
        }
      }
      env = env.OuterEnv as unknown as EnvLike
      depth++
    }
    try {
      const names = Object.keys(scope)
      const fn = new Function(...names, `return (${expr});`)
      return fn(...names.map((n) => scope[n]))
    } catch {
      return undefined
    }
  }

  private clearTempBreakpoints() {
    if (!this.interpreter) return
    for (const id of this.tempBpIds) this.interpreter.removeBreakpointById(id)
    this.tempBpIds = []
  }

  /**
   * Decide whether a non-simple user breakpoint should actually pause.
   * Caller must have set `this.currentStop = stop` before calling so
   * `evaluate()` can resolve identifiers in the paused frame.
   *
   *   • logpoint    — emit the rendered message to console, never pause
   *   • conditional — pause iff the expression is truthy
   *   • hitcount    — pause iff the hit-count expression matches
   */
  private shouldPauseForUserBp(bp: BreakpointRequest & { id: string }): boolean {
    if (bp.type === 'logpoint') {
      const tmpl = bp.message ?? ''
      // Interpolate {expr} segments by evaluating each in the current frame.
      const text = tmpl.replace(/\{([^}]+)\}/g, (_m, expr: string) => {
        const v = this.lookupInFrame(expr.trim())
        if (v === undefined) return `{${expr}}`
        return formatValue(v)
      })
      this.emit({ type: 'console', msg: { level: 'log', text } })
      return false
    }
    if (bp.type === 'conditional') {
      const expr = bp.condition?.trim()
      if (!expr) return true
      const v = this.evaluateCondition(expr)
      return !!v
    }
    if (bp.type === 'hitcount') {
      const hc = this.bpHitConditions.get(bp.id)
      if (!hc) return true
      const next = (this.bpCurrentHits.get(bp.id) ?? 0) + 1
      this.bpCurrentHits.set(bp.id, next)
      return evaluateHitCondition(hc, next)
    }
    return true
  }

  private nodeLocation(node: unknown, module?: SourceTextModuleRecord): { file: string; line: number; column: number } {
    const n = node as { location?: { start?: { line: number; column: number } } }
    const rawLine = n.location?.start?.line ?? 0
    const rawCol = n.location?.start?.column ?? 0
    // In module mode, resolve the file from the module record.
    const jsFile = module ? (this.moduleByRecord.get(module) ?? this.file) : this.file
    const offset = this.files ? 0 : this.lineOffset
    const jsLine = rawLine > 0 ? rawLine - offset : 0

    // Reverse-map JS position → TS position if a source map exists.
    const tsFile = this._jsToTs.get(jsFile)
    if (tsFile) {
      const traceMap = this.sourceMaps.get(tsFile)
      if (traceMap && jsLine > 0) {
        const orig = originalPositionFor(traceMap, { line: jsLine, column: rawCol })
        if (orig.line != null) {
          return { file: tsFile, line: orig.line, column: orig.column ?? 0 }
        }
      }
      return { file: tsFile, line: jsLine, column: rawCol }
    }

    return { file: jsFile, line: jsLine, column: rawCol }
  }

  private functionNameFor(ctx: unknown): string {
    const c = ctx as { Function?: { properties?: unknown } }
    if (!c.Function) return '<anonymous>'
    // engine262 function name lookup is involved; v1 returns the only user fn name
    return MAIN_NAME
  }

  private envKind(env: EnvLike): Scope['kind'] {
    const name = env?.constructor?.name ?? ''
    if (name === 'FunctionEnvironmentRecord') return 'local'
    if (name === 'GlobalEnvironmentRecord') return 'global'
    if (name === 'ModuleEnvironmentRecord') return 'module'
    if (name === 'ObjectEnvironmentRecord') return 'closure'
    return 'block'
  }

  private readEnvBindings(env: EnvLike): Variable[] {
    const out: Variable[] = []
    const declarative = (env as { DeclarativeRecord?: EnvLike }).DeclarativeRecord ?? env
    const bindings = (declarative as { bindings?: ValueMapLike }).bindings
    if (bindings && typeof bindings.entries === 'function') {
      for (const [key, slot] of bindings.entries()) {
        const keyStr = extractString(key)
        if (!keyStr || keyStr.startsWith('__')) continue
        try {
          const s = slot as { value?: unknown } | null | undefined
          const raw = s && 'value' in s && s.value !== undefined ? s.value : slot
          const copied = this.interpreter?.copyFromValue(raw as ValueType)
          const prop = this.describeProperty(keyStr, copied)
          out.push({
            name: prop.name,
            value: prop.value,
            type: prop.type,
            ref: prop.variablesRef,
          })
        } catch {
          out.push({ name: keyStr, value: '<unreadable>', type: 'unknown' })
        }
      }
    }
    return out.sort((a, b) => a.name.localeCompare(b.name))
  }
}

// ── Helpers ──────────────────────────────────────────────────

function scopeName(kind: Scope['kind'], depth: number): string {
  if (kind === 'local') return 'Local'
  if (kind === 'global') return 'Global'
  if (kind === 'module') return 'Module'
  if (kind === 'closure') return `Closure (${depth})`
  return `Block (${depth})`
}

function formatValue(v: unknown): string {
  if (v === undefined) return 'undefined'
  if (v === null) return 'null'
  if (typeof v === 'string') return JSON.stringify(v)
  if (typeof v === 'number' || typeof v === 'boolean' || typeof v === 'bigint') {
    return String(v)
  }
  if (typeof v === 'function') return `[Function: ${(v as { name?: string }).name || 'anonymous'}]`
  try {
    return JSON.stringify(v)
  } catch {
    return String(v)
  }
}

/** Resolve a module specifier relative to the referencing module's path. */
function resolvePath(from: string, specifier: string): string {
  if (!specifier.startsWith('.')) return specifier
  // from = '/src/main.js', specifier = './fibonacci.js' → '/src/fibonacci.js'
  const dir = from.split('/').slice(0, -1).join('/') || '/'
  const parts = specifier.split('/')
  const segments = dir.split('/').filter(Boolean)
  for (const part of parts) {
    if (part === '.' || part === '') continue
    if (part === '..') { segments.pop(); continue }
    segments.push(part)
  }
  return '/' + segments.join('/')
}

function describeType(v: unknown): string {
  if (v === null) return 'null'
  if (Array.isArray(v)) return 'array'
  return typeof v
}

function isExpandable(v: unknown): boolean {
  if (v === null || v === undefined) return false
  if (Array.isArray(v)) return true
  return typeof v === 'object'
}

function previewValue(v: unknown): string {
  if (Array.isArray(v)) return `Array(${v.length})`
  if (v && typeof v === 'object') {
    const keys = Object.keys(v as Record<string, unknown>)
    const head = keys.slice(0, 3).map((k) => {
      const cv = (v as Record<string, unknown>)[k]
      return `${k}: ${shortValue(cv)}`
    }).join(', ')
    const more = keys.length > 3 ? `, …(+${keys.length - 3})` : ''
    return `{${head}${more}}`
  }
  return formatValue(v)
}

function shortValue(v: unknown): string {
  if (v === null) return 'null'
  if (v === undefined) return 'undefined'
  if (Array.isArray(v)) return `Array(${v.length})`
  if (typeof v === 'object') return '{…}'
  if (typeof v === 'string') return v.length > 20 ? JSON.stringify(v.slice(0, 20)) + '…' : JSON.stringify(v)
  if (typeof v === 'function') return 'ƒ'
  return String(v)
}

function extractString(k: unknown): string | null {
  if (typeof k === 'string') return k
  const kw = k as { string?: string; stringValue?: () => string }
  if (typeof kw.string === 'string') return kw.string
  if (typeof kw.stringValue === 'function') return kw.stringValue()
  return null
}

interface EnvLike {
  OuterEnv?: EnvLike
  constructor?: { name?: string }
}

interface ValueMapLike {
  entries(): IterableIterator<[unknown, unknown]>
}

type ValueType = Parameters<Interpreter['copyFromValue']>[0]

// ── Hit-count expression parsing — VS-Code-style ────────────────
//   "5"   → >=5 (stop on hit N and every hit after)
//   "=5"  → eq:5
//   ">5"  → gt:5
//   ">=5" → gte:5
//   "%5"  → mod:5
type HitConditionOp = 'eq' | 'gte' | 'gt' | 'mod'
interface HitCondition { op: HitConditionOp; n: number }

function parseHitCondition(raw: string | number | undefined): HitCondition | null {
  if (raw == null) return null
  if (typeof raw === 'number') return raw > 0 ? { op: 'gte', n: raw } : null
  const m = raw.trim().match(/^(=|>=|>|%)?\s*(\d+)$/)
  if (!m) return null
  const n = parseInt(m[2], 10)
  if (n < 0) return null
  const opMap: Record<string, HitConditionOp> = { '=': 'eq', '>=': 'gte', '>': 'gt', '%': 'mod' }
  const op = m[1] ? opMap[m[1]] : 'gte'
  if (op === 'mod' && n === 0) return null
  return { op, n }
}

function evaluateHitCondition(cond: HitCondition, currentHit: number): boolean {
  switch (cond.op) {
    case 'eq': return currentHit === cond.n
    case 'gt': return currentHit > cond.n
    case 'gte': return currentHit >= cond.n
    case 'mod': return cond.n > 0 && currentHit % cond.n === 0
  }
}
