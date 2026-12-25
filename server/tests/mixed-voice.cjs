// Launched by the Rust browser_voice_round_trip test against an in-memory server.
const { chromium } = require("playwright-core");
const assert = require("node:assert/strict");
async function run() {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    channel: process.env.CHROMIUM ? undefined : "chrome",
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      "--autoplay-policy=no-user-gesture-required",
    ],
  });
  const page = await browser.newPage();
  page.setDefaultTimeout(14000);
  page.on("pageerror", console.error);
  const click = (name) => page.getByRole("button", { name, exact: true }).first().click();
  try {
    await page.addInitScript(() => {
      window.RTCPeerConnection = class extends RTCPeerConnection {
        constructor(...args) {
          super(...args);
          window.peer = this;
        }
      };
    });
    await page.goto(process.argv[2] + "/#join=" + process.argv[3]);
    await page.click("#switchAuth");
    await page.fill("#username", "Browser");
    await page.fill("#password", "browser-test-only");
    await page.click("#submitAuth");
    await page.click("#panel .primary");
    await click("语音大厅");
    for (let i = 0; i < 2; i++) {
      await click("加入语音通话");
      await page.getByText("语音大厅 · 1/1 已连接").waitFor();
      assert.deepEqual(await page.evaluate(() => peer.getTransceivers().map((t) => t.receiver.track.kind)), [
        "audio",
      ]);
      await page.getByText("Desktop · 桌面端 · 已静音", { exact: true }).waitFor();
      await click("开启麦克风");
      await page.getByText("Desktop · 桌面端", { exact: true }).waitFor();
      let inbound;
      for (let n = 0; n < 80; n++) {
        await new Promise((resolve) => setTimeout(resolve, 125));
        inbound = await page.evaluate(async () =>
          [...(await peer.getStats()).values()].find((s) => s.type === "inbound-rtp" && s.kind === "audio"),
        );
        if (inbound?.totalSamplesReceived > 24000 && inbound.totalAudioEnergy > 0.00001) break;
      }
      assert(inbound?.packetsReceived >= 10 && inbound.totalAudioEnergy > 0.00001, JSON.stringify(inbound));
      const candidateType = await page.evaluate(async () => {
        const stats = await peer.getStats();
        const transport = [...stats.values()].find(
          (s) => s.type === "transport" && s.selectedCandidatePairId,
        );
        return stats.get(stats.get(transport.selectedCandidatePairId).localCandidateId).candidateType;
      });
      assert.equal(candidateType, "relay");
      console.log("TURN relay verified");
      console.log("Received", inbound.packetsReceived, "Opus packets, energy", inbound.totalAudioEnergy);
      await click("关闭麦克风");
      await page.getByText("Desktop · 桌面端 · 已静音", { exact: true }).waitFor();
      await click("离开通话");
      await page.waitForSelector("#call", { state: "hidden" });
    }
  } catch (error) {
    console.error(await page.locator("body").innerText());
    console.error(await page.evaluate(() => [window.peer?.connectionState, window.peer?.signalingState]));
    throw error;
  } finally {
    await browser.close();
  }
}
run().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
