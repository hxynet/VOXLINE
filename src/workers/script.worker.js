/// <reference lib="webworker" />
import { transform } from "sucrase";
const post = (message) => self.postMessage(message);
function formatValue(value) {
    if (typeof value === "string")
        return value;
    try {
        return JSON.stringify(value);
    }
    catch {
        return String(value);
    }
}
self.onmessage = (event) => {
    if (event.data?.type === "run")
        void run(event.data.source);
};
async function run(source) {
    let code;
    try {
        code = transform(source, { transforms: ["typescript"] }).code;
    }
    catch (error) {
        post({ type: "error", message: `TypeScript 编译失败：${String(error)}` });
        return;
    }
    const api = {
        log: (...values) => {
            post({ type: "log", text: values.map(formatValue).join(" ") });
        },
        sleep: (ms) => new Promise((resolve) => setTimeout(resolve, Number(ms) || 0)),
        sendKeys: (...keys) => {
            post({ type: "host", method: "sendKeys", args: keys });
        },
        sendText: (text) => {
            post({ type: "host", method: "sendText", args: [text] });
        },
        launchApp: (target) => {
            post({ type: "host", method: "launchApp", args: [target] });
        },
        foregroundTitle: () => "",
    };
    try {
        // 用户代码包进 async 函数：顶层 await 合法；provide 的 API 作为参数注入。
        const factory = new Function("log", "sleep", "sendKeys", "sendText", "launchApp", "foregroundTitle", `return (async () => {\n${code}\n})();`);
        await factory(api.log, api.sleep, api.sendKeys, api.sendText, api.launchApp, api.foregroundTitle);
        post({ type: "done" });
    }
    catch (error) {
        post({
            type: "error",
            message: error instanceof Error ? error.message : String(error),
        });
    }
}
