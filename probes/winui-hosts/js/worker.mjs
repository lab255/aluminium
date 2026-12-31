import { parentPort } from "node:worker_threads";

parentPort.once("message", async () => {
  // The window is up by then.
  await new Promise((done) => setTimeout(done, 2500));
  const began = Date.now();
  try {
    const { default: sharp } = await import("sharp");
    const picture = { create: { width: 8, height: 8, channels: 3, background: "red" } };
    const png = await sharp(picture).resize(4, 4).png().toBuffer();
    parentPort.postMessage(`sharp made ${png.length} bytes in ${Date.now() - began} ms`);
  } catch (error) {
    parentPort.postMessage(`FAILED: ${error}`);
  }
});
parentPort.postMessage("ready");
