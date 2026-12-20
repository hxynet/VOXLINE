import { L } from "../i18n";

// 脚本导出约定：每个脚本用 export 导出一个或多个**无参**函数；
// 调用时只按函数名找脚本，所以不同脚本之间函数名不能重名。

export interface ScriptExport {
  name: string;
  params: string[];
}

const FUNCTION_RE =
  /export\s+(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(([^)]*)\)/g;
const ARROW_RE =
  /export\s+const\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?(?:\(([^)]*)\)|([A-Za-z_$][\w$]*))\s*=>/g;

function splitParams(raw: string): string[] {
  const text = raw.trim();
  if (!text)
    return [];
  return text.split(",").map((part) => part.trim()).filter(Boolean);
}

/** 从脚本源码里取出导出的函数（函数声明和箭头函数都算）。 */
export function parseExports(source: string): ScriptExport[] {
  const found: ScriptExport[] = [];
  for (const match of source.matchAll(FUNCTION_RE)) {
    found.push({ name: match[1], params: splitParams(match[2] ?? "") });
  }
  for (const match of source.matchAll(ARROW_RE)) {
    const raw = match[2] ?? match[3] ?? "";
    found.push({ name: match[1], params: splitParams(raw) });
  }
  // 同名只留第一条（重复声明本身就该让 JS 报错，这里不重复提示）
  const seen = new Set<string>();
  return found.filter((entry) => {
    if (seen.has(entry.name))
      return false;
    seen.add(entry.name);
    return true;
  });
}

/** 单个脚本自身的合法性：至少导出一个函数，每个函数正好一个参数。 */
export function scriptProblem(source: string): string | null {
  const entries = parseExports(source);
  if (entries.length === 0)
    return L(
      "脚本要用 export 导出函数，例如 export function nextSession(mode: string) { … }",
      "Use export to expose functions, e.g. export function nextSession(mode: string) { … }",
    );
  const bad = entries.find((entry) => entry.params.length !== 0);
  if (bad)
    return L(
      `函数 ${bad.name} 不能有参数`,
      `Function ${bad.name} must not take parameters`,
    );
  return null;
}

/** 所有脚本的导出名；`overrides` 用于保存时把当前编辑器里的新内容算进去。 */
export function exportOwners(
  scripts: { name: string; source: string }[],
): Map<string, string[]> {
  const owners = new Map<string, string[]>();
  for (const script of scripts) {
    for (const entry of parseExports(script.source)) {
      const list = owners.get(entry.name) ?? [];
      list.push(script.name);
      owners.set(entry.name, list);
    }
  }
  return owners;
}
