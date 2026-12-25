// Run with playwright-core and a Chromium browser. Uses an isolated in-memory DB.
const { chromium } = require("playwright-core");
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
let url, nativePort;
const server = spawn(
  process.argv[2] || "target/debug/4dm-server",
  [
    "127.0.0.1:" + (process.env.NATIVE_TEST_PORT || 0),
    "--web",
    "127.0.0.1:" + (process.env.WEB_TEST_PORT || 0),
    "--db",
    ":memory:",
    ...(process.env.WEB_TEST_ICE ? ["--web-ice", process.env.WEB_TEST_ICE] : []),
  ],
  { stdio: ["ignore", "pipe", "inherit"], windowsHide: true },
);
// Let the OS assign both ports and wait for the in-memory server to bind them.
const ready = new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error("Test server did not report both ports")), 15000);
  timer.unref();
  server.once("error", reject);
  server.once("exit", (code) => reject(new Error("Test server exited during startup: " + code)));
  const lines = require("node:readline").createInterface({ input: server.stdout });
  lines.on("line", (line) => {
    console.log(line);
    const native = line.match(/^4dm Server listening on 127\.0\.0\.1:(\d+)/);
    const web = line.match(/^4dm Web HTTP on 127\.0\.0\.1:(\d+)/);
    if (native) nativePort = Number(native[1]);
    if (web) url = "http://127.0.0.1:" + web[1];
    if (nativePort && url) {
      clearTimeout(timer);
      resolve();
    }
  });
});
async function native(command) {
  const socket = require("node:net").connect(nativePort, "127.0.0.1");
  const payload = Buffer.from(JSON.stringify(command)),
    head = Buffer.alloc(9);
  head.write("ECH2");
  head[4] = 3;
  head.writeUInt32BE(payload.length, 5);
  socket.write(Buffer.concat([head, payload]));
  const chunks = [];
  for await (const chunk of socket) chunks.push(chunk);
  const result = JSON.parse(Buffer.concat(chunks).subarray(8));
  assert(!result.error, result.error);
  return result;
}
const errors = [];
let browser;
const snap = async (page, name) => {
  if (process.env.SNAPSHOTS)
    await page.screenshot({ animations: "disabled", path: process.env.SNAPSHOTS + "/" + name + ".png" });
};
const button = (page, name) => page.getByRole("button", { name, exact: true }).first();
const click = (page, name) => button(page, name).click();
async function register(page, name, link = url) {
  page.on("pageerror", (e) => {
    errors.push(e.message);
    console.error(e);
  });
  page.on("console", (m) => {
    if (m.type() === "error") console.error(m.text());
  });
  await page.goto(link);
  if (name === "雾岛") {
    await snap(page, "web-login");
    await page.click("#reveal");
    assert.equal(await page.getAttribute("#password", "type"), "text");
    await page.click("#motion");
    await page.waitForSelector("html.still");
    await page.click("#gateTheme");
    await page.reload();
    await page.waitForSelector("html.still.dark");
    await snap(page, "web-night");
    await page.click("#gateTheme");
    await page.click("#motion");
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.waitForSelector("#motion", { state: "hidden" });
    assert.equal(await page.evaluate(() => document.getAnimations().length), 0);
    await page.emulateMedia({ reducedMotion: "no-preference" });
    await page.waitForSelector("#motion");
  } else {
    await snap(page, "web-mobile-login");
  }
  await page.click("#switchAuth");
  assert.equal(await page.getAttribute("#password", "type"), "password");
  await page.fill("#username", name);
  await page.fill("#password", "browser-test-only");
  await page.click("#submitAuth");
  await page.waitForSelector("#shell");
}
async function send(p, text) {
  await p.fill("#draft", text);
  await p.click("#send");
  await p.getByText(text, { exact: true }).first().waitFor();
}
async function run() {
  await ready;
  browser = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    channel: process.env.CHROMIUM ? undefined : "chrome",
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      "--autoplay-policy=no-user-gesture-required",
    ],
  });
  const a = await browser.newPage({ viewport: { width: 1320, height: 824 } });
  const b = await browser.newPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  for (const p of [a, b]) {
    p.setDefaultTimeout(16000);
    await p.addInitScript((forceRelay) => {
      window.links = [];
      window.RTCPeerConnection = class extends RTCPeerConnection {
        constructor(...args) {
          super(...(forceRelay ? [{ ...args[0], iceTransportPolicy: "relay" }] : args));
          window.links.push(this);
        }
      };
    }, !!process.env.WEB_TEST_ICE);
  }
  try {
    await register(a, "雾岛");
    await click(a, "创建或加入社区");
    await click(a, "创建社区");
    await a.getByPlaceholder("社区名称").fill("山野小队");
    await a.getByLabel("自定义邀请码").fill("Trail_77");
    await a.click("#panel .primary");
    await a.waitForSelector("#draft");
    await a.click("#manage");
    await click(a, "编辑社区");
    assert.equal(await a.getByLabel("社区名称").inputValue(), "山野小队");
    await a.getByText("当前邀请码：trail_77").waitFor();
    await a.getByLabel("社区名称").fill("山野俱乐部");
    await a.getByLabel("自定义邀请码").fill("Trail_88");
    await click(a, "保存修改");
    await a.locator("#sideTitle").getByText("山野俱乐部").waitFor();
    for (const name of ["活动公告", "摄影分享", "装备交流"]) {
      await click(a, "添加文字频道");
      await a.fill("#panel input", name);
      await a.click("#panel .primary");
      await a.locator("#title").getByText(name).waitFor();
    }
    await a.fill("#draft", "改名时保留草稿");
    await a.click("#editChannel");
    assert.equal(await a.getByLabel("频道名称").inputValue(), "装备交流");
    await a.getByLabel("频道名称").fill("摄影分享");
    await click(a, "保存修改");
    await a.locator("#panel .error").getByText("同名频道已存在").waitFor();
    await a.getByLabel("频道名称").fill("装备讨论");
    await click(a, "保存修改");
    await a.locator("#title").getByText("装备讨论").waitFor();
    assert.equal(await a.inputValue("#draft"), "改名时保留草稿");
    await a.fill("#draft", "");
    await click(a, "综合讨论");
    await a.click("#invite");
    assert.equal(await a.textContent("#panel code"), "trail_88");
    await click(a, "更换邀请码");
    await a.getByLabel("自定义邀请码").fill("trail_88");
    await click(a, "确认更换邀请码");
    await a.locator("#panel .error").getByText("新邀请码与当前邀请码相同").waitFor();
    await a.getByLabel("自定义邀请码").fill("hill-2026");
    await click(a, "确认更换邀请码");
    await a.waitForSelector("#modal", { state: "hidden" });
    await a.waitForSelector("#toast");
    await a.click("#invite");
    const code = await a.textContent("#panel code");
    assert.equal(code, "hill-2026");
    await a.keyboard.press("Escape");
    await register(b, "小鹿", url + "/#join=" + code);
    await b.click("#panel .primary");
    await b.waitForSelector("#draft");
    assert(await b.isHidden("#editChannel"));
    await send(a, "这周六去北山看日出，有人一起吗？");
    await b.locator("article").first().waitFor();
    await b.click("article .more");
    await click(b, "回复");
    await send(b, "算我一个！几点在山脚集合？");
    await a.locator(".thread").waitFor();
    await a.locator("article .more").last().click();
    await click(a, "收藏");
    await a.locator("article .more").last().click();
    await click(a, "👍");
    await a.locator(".reactions").waitFor();
    await send(a, "早上五点半，东门停车场见。记得带头灯和保温杯。");
    await a.setInputFiles("#file", {
      name: "北山徒步清单.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("头灯、保温杯"),
    });
    await send(a, "整理了一份清单，大家出发前可以对照一下。");
    await b.locator("article .file").waitFor();
    await a.locator("article .more").first().focus();
    const focused = await a.evaluateHandle(() => document.activeElement);
    await send(b, "收到，我再带个三脚架，拍一张合照 📷");
    await a.getByText("收到，我再带个三脚架，拍一张合照 📷").waitFor();
    assert(await focused.evaluate((node) => node.isConnected && document.activeElement === node));
    await focused.dispose();
    await a.locator("#draft").focus();
    await a.mouse.move(1, 1);
    await snap(a, "web-chat");
    await snap(b, "web-mobile");
    await a.fill("#draft", "   ");
    assert(await a.isDisabled("#send"));
    await a.fill("#draft", "取消引用后保留");
    assert(await a.isEnabled("#send"));
    await a.locator("article").first().hover();
    await a.locator("article .quick-reply").first().click();
    await a.waitForSelector("#extras .line");
    await a.keyboard.press("Escape");
    assert.equal(await a.locator("#extras .line").count(), 0);
    assert.equal(await a.inputValue("#draft"), "取消引用后保留");
    await a.fill("#draft", "");
    await a.setViewportSize({ width: 1120, height: 480 });
    await a.locator("#feed").evaluate((feed) => (feed.scrollTop = 0));
    await a.click("#jump");
    await a.waitForSelector("#jump", { state: "hidden" });
    await a.setViewportSize({ width: 1320, height: 824 });
    await a.click("#theme");
    await a.waitForSelector("html.dark");
    await a.waitForFunction(() => !document.getAnimations().length);
    await snap(a, "web-chat-night");
    await a.click("#theme");
    await a.waitForSelector("html:not(.dark)");
    await a.click("article .thread");
    await a.waitForFunction(() => document.querySelectorAll("article").length === 2);
    await click(a, "回到最新");
    await a.fill("#draft", "保留草稿");
    // A failed navigation must leave the current room usable. Fail just the
    // synchronous servers request from this click, never a periodic refresh.
    await button(a, "山野俱乐部").evaluate((button) => {
      const normal = window.fetch;
      window.fetch = (url, init) => {
        if (JSON.parse(init.body).op === "servers") throw new TypeError("offline");
        return normal(url, init);
      };
      button.click();
      window.fetch = normal;
    });
    await a.getByText("连接中断，请检查网络后重试").waitFor();
    assert(await a.isVisible("#draft"));
    assert.equal(await a.inputValue("#draft"), "保留草稿");
    await a.locator("article").first().waitFor();
    await a.click("#search");
    await a.locator("#inboxCover h2").getByText("全部消息").waitFor();
    for (const tab of ["未读", "回复我的", "收藏", "文件", "置顶", "全部"]) {
      await a.locator("#tabs").getByRole("button", { name: tab, exact: true }).click();
      assert.equal(await a.locator("#tabs .active").textContent(), tab);
      assert.equal(await a.locator("#inboxCover > svg").count(), 1);
    }
    await a.fill("#query", "三脚架");
    await a.click("#find button");
    await a.click(".result");
    await a.waitForSelector(".focus");
    await click(a, "回到最新");
    assert.equal(await a.inputValue("#draft"), "保留草稿");
    await a.reload();
    await a.waitForSelector("#draft");
    assert.equal(await a.inputValue("#draft"), "保留草稿");
    await a.setInputFiles("#file", {
      name: "draft.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("test"),
    });
    await a.reload();
    await a.getByText(/请重新选择附件或取消/).waitFor();
    await a.click("#extras button");
    // Simulate a response lost after the server committed the message.
    await a.evaluate(() => {
      const fetchOriginal = window.fetch;
      window.attempts = [];
      window.fetch = async (url, init) => {
        const q = JSON.parse(init.body);
        const result = await fetchOriginal(url, init);
        if (q.op === "send" && q.text === "仅一次") {
          window.attempts.push(q.nonce);
          if (window.attempts.length === 1) throw new TypeError("lost response");
        }
        return result;
      };
    });
    await send(a, "仅一次");
    await click(a, "活动公告");
    await a.fill("#draft", "切换频道也要保留");
    await a.waitForFunction(() => window.attempts.length === 2);
    const attempts = await a.evaluate(() => window.attempts);
    assert(attempts[0] && attempts[0] === attempts[1]);
    await click(a, "综合讨论");
    await a.waitForFunction(() => !document.getElementById("draft").readOnly);
    await a.getByText("仅一次", { exact: true }).waitFor();
    assert.equal(await a.inputValue("#draft"), "");
    assert.equal(await a.getByText("仅一次", { exact: true }).count(), 1);
    await click(a, "活动公告");
    assert.equal(await a.inputValue("#draft"), "切换频道也要保留");
    await click(a, "综合讨论");
    await a.click("#myAvatar");
    await a.setInputFiles("#panel input", {
      name: "photo.png",
      mimeType: "image/png",
      buffer: await a.screenshot(),
    });
    await click(a, "保存头像");
    await a.waitForSelector("#myAvatar img");
    await a.waitForSelector("article .avatar img");
    await a.click("#myAvatar");
    await click(a, "恢复默认头像");
    await a.waitForSelector("#myAvatar img", { state: "detached" });
    await a.waitForSelector("article .avatar img", { state: "detached" });
    await a.click("#manage");
    await click(a, "创建身份组");
    await a.fill("#panel input[type=text], #panel input:not([type])", "只读访客");
    await a.getByLabel("发言和编辑").uncheck();
    assert.equal(await a.getByLabel("上传附件").isChecked(), false);
    await a.getByLabel("加入通话").uncheck();
    assert.equal(await a.getByLabel("编辑社区名称").isChecked(), false);
    if (process.env.SNAPSHOTS) await a.waitForSelector("#toast", { state: "hidden" });
    await snap(a, "web-roles");
    await click(a, "保存身份组");
    await a.locator("#members .person").last().click();
    await click(a, "分配身份组");
    await click(a, "只读访客");
    await b.reload();
    await b.waitForFunction(() => document.getElementById("draft").readOnly);
    assert(await b.locator("#attach").isDisabled());
    await a.click("#manage");
    await click(a, "只读访客");
    await click(a, "删除身份组");
    await click(a, "确认删除身份组");
    await b.waitForFunction(() => !document.getElementById("draft").readOnly);
    await a.click("#search");
    await a.click("#tabs button:nth-child(4)");
    await a.waitForSelector(".result");
    await click(a, "添加好友");
    await a.fill("#panel input", "小鹿");
    await a.click("#panel .primary");
    await b.click("#menu");
    await b.getByText("待接受").waitFor();
    await click(b, "雾岛");
    await click(b, "接受好友请求");
    await click(b, "雾岛");
    await send(b, "私信测试");
    await a.waitForFunction(() => !document.body.textContent.includes("已申请"));
    await click(a, "小鹿");
    await a.getByText("私信测试").waitFor();
    await click(a, "呼叫好友");
    await click(b, "拒绝");
    await a.waitForSelector("#call", { state: "hidden" });
    await click(a, "呼叫好友");
    await click(b, "接听");
    await a.getByText("小鹿 · 1/1 已连接").waitFor();
    await b.getByText("雾岛 · 1/1 已连接").waitFor();
    await a.locator(".volume").fill("40");
    assert.equal(
      await a
        .locator("figure")
        .last()
        .locator("video")
        .evaluate((v) => v.volume),
      0.4,
    );
    await a.evaluate(() => {
      const normal = window.fetch;
      window.fetch = async (url, init) => {
        if (JSON.parse(init.body).op === "web_poll") {
          window.fetch = normal;
          throw new TypeError("dropped poll");
        }
        return normal(url, init);
      };
    });
    await a.getByText(/正在重连/).waitFor();
    await a.getByText("小鹿 · 1/1 已连接").waitFor();
    await click(b, "离开通话");
    await a.waitForSelector("#call", { state: "hidden" });
    await click(a, "山野俱乐部");
    await click(a, "语音大厅");
    await click(a, "加入语音通话");
    await b.click("#menu");
    await click(b, "山野俱乐部");
    await b.click("#menu");
    await click(b, "语音大厅");
    await click(b, "加入语音通话");
    for (const p of [a, b]) await p.getByText("语音大厅 · 1/1 已连接").waitFor();
    await click(a, "开启麦克风");
    await click(b, "开启麦克风");
    await click(a, "开启摄像头");
    for (const p of [a, b]) {
      let heard = false;
      for (let attempt = 0; !heard && attempt < 80; attempt++) {
        await new Promise((resolve) => setTimeout(resolve, 125));
        heard = await p.evaluate(async () => {
          const stats = await window.links.at(-1).getStats();
          return [...stats.values()].some(
            (s) => s.type === "inbound-rtp" && s.kind === "audio" && s.totalAudioEnergy > 0.00001,
          );
        });
      }
      assert(heard, "no incoming browser microphone audio");
    }
    await b.waitForFunction(() =>
      [...document.querySelectorAll("video")].some(
        (v) => !v.hidden && v.videoWidth > 0 && v.srcObject.getAudioTracks().length,
      ),
    );
    if (process.env.WEB_TEST_ICE) {
      for (const p of [a, b]) {
        const local = await p.evaluate(async () => {
          const stats = await window.links.at(-1).getStats();
          const transport = [...stats.values()].find(
            (s) => s.type === "transport" && s.selectedCandidatePairId,
          );
          return stats.get(stats.get(transport.selectedCandidatePairId).localCandidateId).candidateType;
        });
        assert.equal(local, "relay");
      }
      console.log("Both peers sent media over TURN");
    }
    await click(a, "开启共享屏幕");
    await button(a, "关闭共享屏幕").waitFor();
    await a.click("#editChannel");
    await a.getByLabel("变音工坊").uncheck();
    await a.getByLabel("屏幕共享", { exact: true }).uncheck();
    assert(await a.getByLabel("共享系统声音").isDisabled());
    await click(a, "保存修改");
    await a.waitForSelector('#controls button[title="此频道已禁用屏幕共享"]:disabled');
    assert(await a.locator("#videos figure:first-child video").isHidden());
    await a.click("#editChannel");
    assert(!(await a.getByLabel("变音工坊").isChecked()));
    await a.getByLabel("屏幕共享", { exact: true }).check();
    await click(a, "保存修改");
    await click(a, "开启共享屏幕");
    await click(a, "关闭共享屏幕");
    await click(a, "离开通话");
    await b.getByText("语音大厅 · 0/0 已连接").waitFor();
    await click(a, "加入语音通话");
    await b.getByText("语音大厅 · 1/1 已连接").waitFor();
    const token = await a.evaluate(() => JSON.parse(sessionStorage.getItem("4dm")).token);
    const user = await b.evaluate(() => JSON.parse(sessionStorage.getItem("4dm")).id);
    const group = (await native({ op: "servers", token })).items[0].id;
    await b.evaluate(
      () =>
        (window.activeMic = window.links
          .at(-1)
          .getSenders()
          .find((t) => t.track?.kind === "audio").track),
    );
    await native({ op: "kick", token, server: group, user });
    await b.waitForFunction(
      () => window.activeMic.readyState === "ended" && document.getElementById("call").hidden,
    );
    await click(a, "离开通话");
    await a.click("#myAvatar");
    await click(a, "退出其他登录");
    await click(a, "确认退出其他登录");
    await a.waitForSelector("#modal", { state: "hidden" });
    await a.click("#myAvatar");
    await click(a, "修改密码");
    await a.getByPlaceholder("当前密码").fill("browser-test-only");
    await a.getByPlaceholder("新密码（8 到 128 个字符）").fill("browser-updated");
    const repeat = a.getByPlaceholder("再次输入新密码");
    await repeat.fill("mismatch");
    await click(a, "修改并重新登录");
    await a.getByText("两次输入的新密码不一致").waitFor();
    await repeat.fill("browser-updated");
    await click(a, "修改并重新登录");
    await a.waitForSelector("#auth");
    assert.equal(await a.evaluate(() => sessionStorage.getItem("4dm")), null);
    await a.fill("#username", "雾岛");
    await a.fill("#password", "browser-updated");
    await a.click("#submitAuth");
    await a.waitForSelector("#shell");
    await a.click("#logout");
    await a.waitForSelector("#auth");
    assert.equal(await a.evaluate(() => sessionStorage.getItem("4dm-drafts")), null);
    assert.deepEqual(errors, []);
    console.log("Browser checks passed");
  } catch (e) {
    for (const [p, name] of [
      [a, "errA"],
      [b, "errB"],
    ]) {
      await snap(p, name);
      console.log(await p.locator("body").innerText());
    }
    throw e;
  }
}
run()
  .catch((e) => {
    console.error(e);
    process.exitCode = 1;
  })
  .finally(async () => {
    await browser?.close();
    server.kill();
  });
