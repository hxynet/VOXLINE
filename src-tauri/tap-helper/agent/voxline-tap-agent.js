'use strict';
// VOXLINE 按键过滤 agent（独立实现）。
//
// 目标：在设备的 UMDF 宿主进程里，拦下 HID copy 报文，把遥控器的按键从报文里抹掉
// （不让它变成系统按键），同时把按键边沿用 send() 上报给控制端。
//
// 两个阶段：
//   阶段一：钩 ntdll!NtDeviceIoControlFile 的 copy IOCTL，按设备档案解析并抹键。
//           安全性由控制端的「宿主独占性校验」保证（这个宿主只托管我们这一只设备）。
//   阶段二：来源绑定 —— 不靠报告内容/句柄号/进程去猜设备，而是从调用点反推：
//           返回地址 → 函数范围 → 设备栈指针 → vtable 接口校验 → 设备注册表键
//           → ContainerID → 设备身份 key，和控制端算出来的 key 比对，对不上就不碰。

const COPY_IOCTL = 0x80018483;
const LEASE_MS = 2000;
const PROFILE_DEFAULT = { length: 9, prefix: '010000', offset: 3, width: 2, slots: 3, usage: 0x003e, swallow: true };

let profile = Object.assign({}, PROFILE_DEFAULT);
let selectedKey = null;      // 阶段二：控制端算出的设备身份（64 位十六进制），null = 不绑定
// 来源绑定绑不上时的退路：按报告布局（前缀 + 长度必须完全一致）认这次报文。
// 只在档案带前缀时开，否则布局太通用，容易把同宿主里别的设备当成自己。
let layoutFallback = false;
// 调试事件有预算：两条钩子共用，够定位问题又不会把日志刷爆。
let debugLeft = 80;
function debug(fields) {
  if (debugLeft-- > 0) emit(Object.assign({ kind: 'debug' }, fields));
}
// 驱动回调钩子装上了没有：装上后边沿由它按蓝牙 MAC 上报，ntdll 钩子只负责抹键。
let driverHookActive = false;
let leaseDeadline = 0;
let hookInstalled = false;
let started = false;

const pressed = new Set();               // 当前按下的 usage（用于算边沿）
let voiceHeld = false;                   // 语音键是否按着（抹键后系统看不到它，得由我们上报）
const handleKeys = new Map();             // 句柄 → 设备身份
const callsiteLoads = new Map();          // 返回地址 → { base, disp }
const vtableFields = new Map();           // vtable → 注册表键字段偏移
const threadFrames = new Map();           // 线程 → 本次调用的现场

// ── 小工具 ────────────────────────────────────────────────────────────────

function hex(address, size) {
  const bytes = address.readByteArray(size);
  const view = new Uint8Array(bytes);
  let out = '';
  for (let i = 0; i < view.length; i++) out += view[i].toString(16).padStart(2, '0');
  return out;
}

function insideModule(module, address, size) {
  const span = size === undefined ? 1 : size;
  return address.compare(module.base) >= 0 && address.add(span).compare(module.base.add(module.size)) <= 0;
}

function emit(event) {
  send(event);
}

// ── SHA-256（纯 JS，避免依赖 bcrypt）──────────────────────────────────────

const SHA_K = [
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

function sha256(bytes) {
  const h = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const padded = Array.from(bytes);
  const bitLength = bytes.length * 8;
  padded.push(0x80);
  while (padded.length % 64 !== 56) padded.push(0);
  for (let i = 7; i >= 0; i--) padded.push((bitLength >>> (i * 8)) & 0xff);
  const w = new Int32Array(64);
  for (let offset = 0; offset < padded.length; offset += 64) {
    for (let i = 0; i < 16; i++) {
      w[i] = (padded[offset + i * 4] << 24) | (padded[offset + i * 4 + 1] << 16) |
             (padded[offset + i * 4 + 2] << 8) | padded[offset + i * 4 + 3];
    }
    for (let i = 16; i < 64; i++) {
      const s0 = ((w[i - 15] >>> 7) | (w[i - 15] << 25)) ^ ((w[i - 15] >>> 18) | (w[i - 15] << 14)) ^ (w[i - 15] >>> 3);
      const s1 = ((w[i - 2] >>> 17) | (w[i - 2] << 15)) ^ ((w[i - 2] >>> 19) | (w[i - 2] << 13)) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
    }
    let [a, b, c, d, e, f, g, hh] = h;
    for (let i = 0; i < 64; i++) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const t1 = (hh + S1 + ch + SHA_K[i] + w[i]) | 0;
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (S0 + maj) | 0;
      hh = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
    }
    h[0] = (h[0] + a) | 0; h[1] = (h[1] + b) | 0; h[2] = (h[2] + c) | 0; h[3] = (h[3] + d) | 0;
    h[4] = (h[4] + e) | 0; h[5] = (h[5] + f) | 0; h[6] = (h[6] + g) | 0; h[7] = (h[7] + hh) | 0;
  }
  return h.map((value) => (value >>> 0).toString(16).padStart(8, '0')).join('');
}

function asciiBytes(text) {
  const out = [];
  for (let i = 0; i < text.length; i++) out.push(text.charCodeAt(i) & 0xff);
  return out;
}

// 设备身份：SHA-256("RemoteMic physical remote v1\0" + 容器 GUID 的 16 字节)。
function identityFromContainer(text) {
  const canonical = String(text || '').trim().replace(/[{}-]/g, '');
  if (!/^[0-9a-f]{32}$/i.test(canonical)) return null;
  if (/^0{31}[01]$/.test(canonical)) return null;
  const bytes = asciiBytes('RemoteMic physical remote v1\0')
    .concat(canonical.match(/../g).map((pair) => parseInt(pair, 16)));
  return sha256(bytes);
}

// ── 报告解析与抹键（阶段一核心）──────────────────────────────────────────

function setProfile(raw) {
  if (raw === null || raw === undefined) {
    profile = Object.assign({}, PROFILE_DEFAULT);
    return true;
  }
  // 应用给的档案是嵌套的（report: {…} + voice_usage）；扁平写法也认，方便单独调试。
  const source = raw.report && typeof raw.report === 'object' ? raw.report : raw;
  const { length, prefix, offset, width, slots } = source;
  const usage = raw.usage !== undefined ? raw.usage : (raw.voice_usage !== undefined ? raw.voice_usage : 0);
  const swallow = raw.swallow !== false;
  if (!Number.isInteger(length) || length < 2 || length > 64) return false;
  if (typeof prefix !== 'string' || !/^[0-9a-f]*$/.test(prefix) || prefix.length % 2 ||
      prefix.length >= length * 2) return false;
  if (!Number.isInteger(offset) || offset < prefix.length / 2 || offset >= length) return false;
  if (width !== 1 && width !== 2) return false;
  if (!Number.isInteger(slots) || slots < 1 || slots > 16 || offset + width * slots > length) return false;
  if (!Number.isInteger(usage) || usage < 0 || usage > 0xffff) return false;
  profile = { length, prefix, offset, width, slots, usage, swallow };
  return true;
}

function slotUsage(head, index) {
  const at = (profile.offset + index * profile.width) * 2;
  const slot = head.slice(at, at + profile.width * 2);
  // 槽位是小端：宽 2 字节时高字节在后面。
  return profile.width === 2
    ? parseInt(slot.slice(2, 4) + slot.slice(0, 2), 16)
    : parseInt(slot, 16);
}

// 报告里当前按下的 usage 集合；布局对不上返回 null。
function reportUsages(raw) {
  if (typeof raw !== 'string' || raw.length < profile.length * 2) return null;
  const head = raw.slice(0, profile.length * 2);
  if (!head.startsWith(profile.prefix)) return null;
  const next = new Set();
  for (let index = 0; index < profile.slots; index++) {
    const usage = slotUsage(head, index);
    if (usage !== 0) next.add(usage);
  }
  return next;
}

function reportEdges(next) {
  for (const usage of pressed) {
    if (!next.has(usage)) emit({ kind: 'usage', usage, down: false });
  }
  for (const usage of next) {
    if (!pressed.has(usage)) emit({ kind: 'usage', usage, down: true });
  }
  pressed.clear();
  next.forEach((usage) => pressed.add(usage));
  // 语音键：按键槽位被抹掉后系统收不到它，触发听写要靠这条边沿。
  const voiceDown = profile.usage !== 0 && next.has(profile.usage);
  if (voiceDown !== voiceHeld) {
    voiceHeld = voiceDown;
    emit({ kind: 'mic_edge', down: voiceDown });
  }
}

// 把按键槽位清零：语音键之外的键也一起抹，避免漏成 F5、右键菜单之类。
function wipeSlots(buffer) {
  if (!profile.swallow) return false;
  const before = hex(buffer, profile.length);
  let changed = false;
  const bytes = new Uint8Array(buffer.readByteArray(profile.length));
  for (let index = 0; index < profile.slots; index++) {
    for (let width = 0; width < profile.width; width++) {
      const at = profile.offset + index * profile.width + width;
      if (bytes[at] !== 0) {
        bytes[at] = 0;
        changed = true;
      }
    }
  }
  if (changed) buffer.writeByteArray(bytes);
  return changed && before !== hex(buffer, profile.length);
}

// ── 来源绑定（阶段二）────────────────────────────────────────────────────

function nativeApi() {
  if (nativeApi.cache !== undefined) return nativeApi.cache;
  try {
    const ntdll = Process.getModuleByName('ntdll.dll');
    const advapi = Process.getModuleByName('advapi32.dll');
    nativeApi.cache = {
      lookup: new NativeFunction(ntdll.getExportByName('RtlLookupFunctionEntry'), 'pointer', ['pointer', 'pointer', 'pointer']),
      queryKey: new NativeFunction(ntdll.getExportByName('NtQueryKey'), 'int', ['pointer', 'int', 'pointer', 'uint', 'pointer']),
      regQuery: new NativeFunction(advapi.getExportByName('RegQueryValueExW'), 'long', ['pointer', 'pointer', 'pointer', 'pointer', 'pointer', 'pointer']),
      regOpen: new NativeFunction(advapi.getExportByName('RegOpenKeyExW'), 'long', ['pointer', 'pointer', 'uint', 'uint', 'pointer']),
      regClose: new NativeFunction(advapi.getExportByName('RegCloseKey'), 'long', ['pointer']),
    };
  } catch (_error) {
    nativeApi.cache = null;
  }
  return nativeApi.cache;
}

// 从调用点反推「设备栈指针」所在字段：thiscall 约定下 call 之前 rcx 装着它。
function callsiteLoad(module, returnAddress) {
  const api = nativeApi();
  if (api === null || !insideModule(module, returnAddress)) return null;
  const cacheKey = returnAddress.toString();
  if (callsiteLoads.has(cacheKey)) return callsiteLoads.get(cacheKey);
  let result = null;
  try {
    const imageBase = Memory.alloc(8);
    const entry = api.lookup(returnAddress.sub(1), imageBase, ptr(0));
    if (entry.isNull() || !imageBase.readPointer().equals(module.base)) return null;
    let cursor = module.base.add(entry.readU32());
    const end = module.base.add(entry.add(4).readU32());
    if (!insideModule(module, cursor) || returnAddress.compare(end) > 0 ||
        returnAddress.sub(cursor).toUInt32() > 8192) return null;
    let candidate = null;
    while (cursor.compare(returnAddress) < 0) {
      const instruction = Instruction.parse(cursor);
      const next = instruction.next;
      if (next.compare(returnAddress) > 0) break;
      const ops = instruction.operands;
      const isPointerLoad = instruction.mnemonic === 'mov' && ops.length === 2 &&
        ops[0].type === 'reg' && ops[0].value === 'rcx' &&
        ops[1].type === 'mem' && ops[1].size === 8;
      if (isPointerLoad) {
        const mem = ops[1].value;
        if (!mem.index && !mem.segment && Number.isInteger(mem.disp) && mem.disp > 0 && mem.disp <= 4096 &&
            /^(rbx|rbp|rsi|rdi|r12|r13|r14|r15)$/.test(mem.base)) {
          candidate = { base: mem.base, disp: mem.disp };
        } else {
          candidate = null;
        }
      } else if (instruction.mnemonic === 'call' && next.equals(returnAddress)) {
        result = candidate;
      } else if (!/^(mov|lea|nop)$/.test(instruction.mnemonic) ||
                 (ops[0] && ops[0].type === 'reg' && !/^(rax|eax|r8|r8d|r9|r9d|rdx|edx)$/.test(ops[0].value))) {
        // 其它会改寄存器的指令让候选失效，避免把过期的指针当成设备栈。
        candidate = null;
      }
      cursor = next;
    }
  } catch (_error) {
    result = null;
  }
  if (callsiteLoads.size < 64) callsiteLoads.set(cacheKey, result);
  return result;
}

// 用 vtable 里 QueryInterface 比较的 IID 确认这是 UMDF 设备栈接口。
function isDeviceStackInterface(module, queryInterface) {
  const api = nativeApi();
  if (api === null || !insideModule(module, queryInterface)) return false;
  const imageBase = Memory.alloc(8);
  const entry = api.lookup(queryInterface, imageBase, ptr(0));
  if (entry.isNull() || !imageBase.readPointer().equals(module.base) ||
      !module.base.add(entry.readU32()).equals(queryInterface)) return false;
  const end = module.base.add(entry.add(4).readU32());
  if (!insideModule(module, end.sub(1)) || end.sub(queryInterface).toUInt32() > 512) return false;
  // 不调用 QueryInterface/AddRef，也不执行任何未公开方法：只读它比较的 IID 两半。
  const wanted = '7a2dfa5b66f7d34a959ed8fe0f0e83e1';
  let cursor = queryInterface;
  let previous = null;
  let low = false;
  let high = false;
  while (cursor.compare(end) < 0) {
    const instruction = Instruction.parse(cursor);
    const ops = instruction.operands;
    if (instruction.next.compare(end) > 0) return false;
    if (previous && /^(sub|cmp)$/.test(instruction.mnemonic) && ops.length === 2 &&
        ops[0].type === 'reg' && ops[0].value === 'rax' && ops[1].type === 'mem' &&
        ops[1].size === 8 && ops[1].value.base === 'rip') {
      const before = previous.operands;
      if (previous.mnemonic === 'mov' && before.length === 2 && before[0].type === 'reg' &&
          before[0].value === 'rax' && before[1].type === 'mem' && before[1].size === 8 &&
          before[1].value.base === 'rdx' && !before[1].value.index) {
        const half = before[1].value.disp;
        const address = instruction.next.add(ops[1].value.disp).sub(half);
        if ((half === 0 || half === 8) && insideModule(module, address, 16) && hex(address, 16) === wanted) {
          if (half === 0) low = true; else high = true;
        }
      }
    }
    previous = instruction;
    cursor = instruction.next;
  }
  return low && high;
}

// 对象里「设备注册表键」字段：解码 vtable 第 31 槽的 getter，而不是硬编码偏移。
function deviceRegistryKey(module, object) {
  const api = nativeApi();
  if (api === null) return null;
  const vtable = object.readPointer();
  if (!insideModule(module, vtable, 32 * 8)) return null;
  const cached = vtableFields.get(vtable.toString());
  if (cached !== undefined) return object.add(cached).readPointer();
  if (!isDeviceStackInterface(module, vtable.readPointer())) return null;
  const getter = vtable.add(31 * 8).readPointer();
  if (!insideModule(module, getter, 16)) return null;
  const instruction = Instruction.parse(getter);
  const ops = instruction.operands;
  const field = instruction.mnemonic === 'mov' && ops.length === 2 && ops[0].type === 'reg' &&
    ops[0].value === 'rax' && ops[1].type === 'mem' && ops[1].size === 8 &&
    ops[1].value.base === 'rcx' && !ops[1].value.index && Number.isInteger(ops[1].value.disp)
    ? ops[1].value.disp : null;
  if (field === null || Instruction.parse(instruction.next).mnemonic !== 'ret') return null;
  if (vtableFields.size < 64) vtableFields.set(vtable.toString(), field);
  return object.add(field).readPointer();
}

function readContainerId(api, key) {
  const size = Memory.alloc(4);
  const type = Memory.alloc(4);
  const value = Memory.alloc(80);
  type.writeU32(0);
  size.writeU32(80);
  const name = Memory.allocUtf16String('ContainerID');
  const status = api.regQuery(key, name, ptr(0), type, value, size);
  if (status !== 0 || type.readU32() !== 1) return null;
  const bytes = size.readU32();
  if (bytes !== 74 && bytes !== 78) return null;
  return value.readUtf16String(bytes / 2 - 1);
}

// 注册表键 → 设备身份：校验键路径形状，只认本设备的实例键 / Device Parameters。
function deviceKeyFromRegistry(api, key) {
  if (key === null || key.isNull()) return null;
  const buffer = Memory.alloc(8192);
  const needed = Memory.alloc(4);
  if (api.queryKey(key, 3, buffer, 8192, needed) !== 0) return null;
  const length = buffer.readU32();
  if (length === 0 || length > 8188 || length % 2 !== 0) return null;
  const path = buffer.add(4).readUtf16String(length / 2);
  const parts = path.split('\\');
  const lower = parts.map((part) => part.toLowerCase());
  if (lower.slice(0, 4).join('\\') !== '\\registry\\machine\\system') return null;
  if (!/^(currentcontrolset|controlset[0-9]{3})$/.test(lower[4] || '')) return null;
  if (lower[5] !== 'enum') return null;
  if (parts.length < 9 || parts.slice(4).some((part) => !part || part.indexOf('\0') >= 0)) return null;
  const tail = lower.slice(9);
  if (tail.length > 1 || (tail.length === 1 && tail[0] !== 'device parameters')) return null;
  if (tail.length === 0) {
    const container = readContainerId(api, key);
    return container === null ? null : identityFromContainer(container);
  }
  // Device Parameters：打开上一级的实例键再读 ContainerID。
  const root = Memory.alloc(Process.pointerSize);
  const sub = Memory.allocUtf16String(parts.slice(3, 9).join('\\'));
  if (api.regOpen(ptr('0xffffffff80000002'), sub, 0, 1, root) !== 0) return null;
  try {
    const container = readContainerId(api, root.readPointer());
    return container === null ? null : identityFromContainer(container);
  } finally {
    api.regClose(root.readPointer());
  }
}

// 这次 copy 属于哪只设备；绑不上就返回 null（宁可不动，也不猜）。
function resolveDevice(context, returnAddress, handle) {
  const api = nativeApi();
  if (api === null) return null;
  const module = Process.findModuleByAddress(returnAddress);
  if (module === null || module.name.toLowerCase() !== 'wudfhost.exe') return null;
  const load = callsiteLoad(module, returnAddress);
  if (load === null) return null;
  const object = context[load.base];
  if (!object || object.isNull()) return null;
  if (!object.add(load.disp).readPointer().equals(handle)) return null;
  const registryKey = deviceRegistryKey(module, object);
  if (registryKey === null || registryKey.isNull()) return null;
  const cached = handleKeys.get(handle.toString());
  if (cached && cached.object.equals(object) && cached.registryKey.equals(registryKey)) return cached.key;
  const key = deviceKeyFromRegistry(api, registryKey);
  if (key !== null && handleKeys.size < 64) {
    handleKeys.set(handle.toString(), { object, registryKey, key });
  }
  return key;
}

// ── 钩子 ─────────────────────────────────────────────────────────────────

function installHook() {
  if (hookInstalled) return true;
  const ntdll = Process.getModuleByName('ntdll.dll');
  // 调试按报文形状去重：同一宿主里别的设备（鼠标之类）会把日志刷爆，
  // 我们只关心「解析成功 / 绑定成功 / 第一次见到的新形状」。
  let otherIoctls = 0;
  let layoutLogged = false;
  const seenShapes = new Set();
  Interceptor.attach(ntdll.getExportByName('NtDeviceIoControlFile'), {
    onEnter(args) {
      this.active = false;
      try {
        const code = args[5].toUInt32() >>> 0;
        if (code !== COPY_IOCTL) {
          // 钩子确实在跑的话，这里能看到别的 IOCTL；一条都不来就说明钩子没生效。
          otherIoctls += 1;
          if (otherIoctls % 2000 === 1) debug({ stage: 'other_ioctl', code: code.toString(16), seen: otherIoctls });
          return;
        }
        const outputLength = args[9].toInt32();
        if (outputLength < 2 || args[8].isNull()) {
          debug({ stage: 'short_output', output_length: outputLength });
          return;
        }
        this.active = true;
        this.buffer = args[8];
        this.length = Math.min(outputLength, 64);
        this.handle = args[0];
        this.module = (Process.findModuleByAddress(this.returnAddress) || { name: '?' }).name;
        // 阶段二：进入时上下文还在，这时把设备和这次调用绑上。
        this.key = selectedKey === null ? null : resolveDevice(this.context, this.returnAddress, args[0]);
        this.bound = this.key !== null && this.key !== undefined;
      } catch (error) {
        this.active = false;
        debug({ stage: 'enter_error', message: String(error) });
      }
    },
    onLeave(retval) {
      if (!this.active) return;
      try {
        const raw = hex(this.buffer, this.length);
        const next = reportUsages(raw);
        const shape = `${this.length}:${raw.slice(0, 4)}`;
        const interesting = next !== null || this.bound === true || !seenShapes.has(shape);
        if (interesting && seenShapes.size < 16) {
          seenShapes.add(shape);
          debug({
            stage: 'leave',
            raw,
            parsed: next !== null,
            bound: this.bound === true,
            match: this.key === selectedKey,
            module: this.module,
            output_length: this.length,
          });
        }
        if (retval.toUInt32() !== 0) return;
        if (next === null) return;
        // 绑定了设备身份时，只动选中设备的那份报文。
        // 这台机器上 UMDF 走 KernelBase!DeviceIoControl，调用点不在 wudfhost.exe 里，
        // 来源绑定绑不上；这时退到「报告布局完全一致（reportUsages 已校验前缀+长度）」才动。
        const bound = this.key === selectedKey;
        const viaLayout = !bound && layoutFallback;
        if (selectedKey !== null && !bound && !viaLayout) return;
        if (viaLayout && !layoutLogged) {
          layoutLogged = true;
          debug({ stage: 'layout_fallback', raw, module: this.module });
        }
        wipeSlots(this.buffer);
        // 无论驱动回调钩子是否在跑，过滤路径都按档案布局上报 usage 边沿：驱动钩子只处理
        // 它认识的 2 字节报告，HID-over-GATT 的 9 字节键盘报告（音量键、返回键等）只能靠这里。
        // reportEdges 按集合差弹边沿，两条钩子都上报也不会重复。
        reportEdges(next);
      } catch (error) {
        debug({ stage: 'leave_error', message: String(error) });
      }
    },
  });
  hookInstalled = true;
  emit({ kind: 'probe', ioctl: 0, input_length: Process.id, output_length: 0 });
  return true;
}

// ── 驱动回调钩子（按设备身份绑定）───────────────────────────────────────
// HID-over-GATT 驱动的 OnReportValueChanged：第一个参数是适配器对象（里面带蓝牙 MAC），
// 第三个参数是报告缓冲对象。这里按 MAC 认设备，不看报文形状 —— 同宿主里别的设备
// （鼠标、另一只遥控器）不会被当成自己。

// 报告缓冲对象换访问接口用的 IID。
const REPORT_ACCESS_IID = [
  0xef, 0x0f, 0x5a, 0x90, 0x53, 0xbc, 0xdf, 0x11,
  0x8c, 0x49, 0x00, 0x1e, 0x4f, 0xc6, 0x86, 0xda,
];

function hexBytes(bytes) {
  return Array.from(bytes).map((value) => value.toString(16).padStart(2, '0')).join('');
}

function vtableMethod(object, slot, result, args) {
  return new NativeFunction(
    object.readPointer().add(slot * Process.pointerSize).readPointer(), result, args);
}

// 适配器对象前 64 字节里找蓝牙 MAC：不同构建放的位置不一样，正反两种字节序都试。
function addressMatches(object, forward, backward) {
  if (object.isNull()) return false;
  const bytes = new Uint8Array(object.readByteArray(64));
  for (let start = 0; start + 6 <= bytes.length; start++) {
    let sameForward = true;
    let sameBackward = true;
    for (let index = 0; index < 6; index++) {
      if (bytes[start + index] !== forward[index]) sameForward = false;
      if (bytes[start + index] !== backward[index]) sameBackward = false;
      if (!sameForward && !sameBackward) break;
    }
    if (sameForward || sameBackward) return true;
  }
  return false;
}

// 报告缓冲对象 → 报文字节：先问大小，再换出访问接口取字节，用完释放。
function readDriverReport(buffer, iid) {
  if (buffer.isNull()) return null;
  const sizeOut = Memory.alloc(4);
  if (vtableMethod(buffer, 7, 'int', ['pointer', 'pointer'])(buffer, sizeOut) !== 0) return null;
  const size = sizeOut.readU32();
  if (size !== 2 && size !== 8) return null;
  const accessOut = Memory.alloc(Process.pointerSize);
  if (vtableMethod(buffer, 0, 'int', ['pointer', 'pointer', 'pointer'])(buffer, iid, accessOut) !== 0) {
    return null;
  }
  const access = accessOut.readPointer();
  try {
    const bytesOut = Memory.alloc(Process.pointerSize);
    if (vtableMethod(access, 3, 'int', ['pointer', 'pointer'])(access, bytesOut) !== 0) return null;
    return { size, bytes: new Uint8Array(bytesOut.readPointer().readByteArray(size)) };
  } finally {
    vtableMethod(access, 2, 'uint32', ['pointer'])(access);
  }
}

function installDriverHook(driver) {
  if (!driver || typeof driver.modulePath !== 'string' || !Number.isInteger(driver.rva) ||
      !Array.isArray(driver.address) || driver.address.length !== 6) {
    debug({ stage: 'driver_not_configured' });
    return false;
  }
  const module = Process.findModuleByName('microsoft.bluetooth.profiles.hidovergatt.dll');
  if (module === null) {
    debug({ stage: 'driver_module_missing' });
    return false;
  }
  const normalize = (path) => String(path).toLowerCase().replace(/\\/g, '/');
  if (normalize(module.path) !== normalize(driver.modulePath)) {
    debug({ stage: 'driver_module_mismatch', path: module.path });
    return false;
  }
  const forward = driver.address.slice(0, 6);
  const backward = forward.slice().reverse();
  const iid = Memory.alloc(16);
  iid.writeByteArray(REPORT_ACCESS_IID);
  try {
    Interceptor.attach(module.base.add(driver.rva), {
      onEnter(args) {
        try {
          if (!addressMatches(args[0], forward, backward)) return;
          const report = readDriverReport(args[2], iid);
          if (report === null) return;
          if (report.size !== 2) {
            // 8 字节报告是另一个型号家族（首字节是键码），我们的档案按 usage 认，不处理。
            debug({ stage: 'driver_report_8', hex: hexBytes(report.bytes) });
            return;
          }
          const usage = report.bytes[0] | (report.bytes[1] << 8);
          const next = new Set();
          if (usage !== 0) next.add(usage);
          reportEdges(next);
        } catch (error) {
          debug({ stage: 'driver_error', message: String(error) });
        }
      },
    });
  } catch (error) {
    debug({ stage: 'driver_attach_failed', message: String(error) });
    return false;
  }
  debug({ stage: 'driver_hook_ready', rva: driver.rva });
  return true;
}

// ── 控制接口 ─────────────────────────────────────────────────────────────

rpc.exports = {
  start(key, rawProfile, options) {
    if (started) {
      emit({ kind: 'error', reason: 'already_started' });
      return false;
    }
    if (!setProfile(rawProfile)) {
      emit({ kind: 'error', reason: 'profile_invalid' });
      return false;
    }
    const bind = key !== null && key !== undefined && /^[0-9a-f]{64}$/.test(key);
    if (options && options.usagesOnly === true) {
      selectedKey = null;
    } else if (bind) {
      selectedKey = key;
    } else {
      emit({ kind: 'error', reason: 'key_invalid' });
      return false;
    }
    if (!installHook()) {
      emit({ kind: 'error', reason: 'hook_failed' });
      return false;
    }
    // 档案带前缀才允许布局回退：前缀 + 长度一起才够区分同宿主里的其它设备。
    layoutFallback = !(options && options.layoutFallback === false) && profile.prefix.length >= 2;
    // 驱动回调钩子装上了就按蓝牙 MAC 认设备；装不上（模块没载入/地址没定位到）退回布局回退。
    driverHookActive = installDriverHook(options ? options.driver : null);
    started = true;
    leaseDeadline = Date.now() + LEASE_MS;
    pressed.clear();
    voiceHeld = false;
    emit({ kind: 'mic_ready' });
    return true;
  },
  renew() {
    if (!started || Date.now() > leaseDeadline) return false;
    leaseDeadline = Date.now() + LEASE_MS;
    return true;
  },
  stop() {
    started = false;
    leaseDeadline = 0;
    pressed.clear();
    voiceHeld = false;
    return true;
  },
};
