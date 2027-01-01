import { spawn } from "node:child_process";
import { once } from "node:events";
import { chromium } from "playwright";
import { preview } from "vite";

const FRAMES_PER_SECOND = 30;
const formats = [
  { file: "dist-promo/promo-vertical.mp4", width: 1080, height: 1920 },
  { file: "dist-promo/promo-horizontal.mp4", width: 1920, height: 1080 },
];

const server = await preview({ preview: { port: 4179 } });
const browser = await chromium.launch();

for (const { file, width, height } of formats) {
  const page = await browser.newPage({ viewport: { width, height } });
  await page.goto(`${server.resolvedUrls.local[0]}promo.html?render`);
  await page.waitForFunction(() => window.promo);
  const frames = Math.round((await page.evaluate(() => window.promo.duration)) * FRAMES_PER_SECOND);
  const ffmpeg = spawn(
    "ffmpeg",
    ["-y", "-loglevel", "error", "-f", "image2pipe", "-framerate", String(FRAMES_PER_SECOND), "-i", "-",
      "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20", "-preset", "slow", "-movflags", "+faststart", file],
    { stdio: ["pipe", "inherit", "inherit"] },
  );
  for (let frame = 0; frame < frames; frame++) {
    await page.evaluate((seconds) => window.promo.seek(seconds), frame / FRAMES_PER_SECOND);
    if (!ffmpeg.stdin.write(await page.screenshot({ type: "jpeg", quality: 95 }))) await once(ffmpeg.stdin, "drain");
  }
  ffmpeg.stdin.end();
  const [code] = await once(ffmpeg, "close");
  if (code !== 0) throw new Error(`ffmpeg failed for ${file}`);
  await page.close();
  console.log(file, frames);
}

await browser.close();
server.httpServer.close();
