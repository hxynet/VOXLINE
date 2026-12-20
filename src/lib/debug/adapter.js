// Generic debug adapter interface.
//
// Implementations live alongside:
//   • DapAdapter — talks to a remote CDP↔DAP bridge over a DebugChannel.
//   • Engine262BrowserAdapter — executes user code in a browser sandbox.
//   • Any custom adapter (test doubles, Electron IPC, etc.) that satisfies
//     the `DebugAdapter` interface.
export {};
