import assert from "node:assert/strict";
import { chromium } from "playwright-core";

const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
});

try {
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const errors = [];
  page.setDefaultTimeout(8000);
  page.on("pageerror", error => errors.push(error.message));
  page.on("console", message => {
    if (message.type() === "error") console.error(message.text());
  });
  const titles = page.waitForResponse(response =>
    response.url().includes("/api/v1/library/titles?kind=movie&side=local") && response.ok());
  await page.goto(`${process.argv[2]}/app/`);
  await titles;
  await page.locator("canvas[data-rune-canvas]").first().waitFor();
  const movie = page.getByRole("button", { name: /Browser Test Movie/ }).first();
  const tap = async locator => {
    await locator.waitFor();
    const rect = await locator.boundingBox();
    assert.ok(rect && rect.width > 0 && rect.height > 0);
    await page.touchscreen.tap(rect.x + rect.width / 2, rect.y + rect.height / 2);
  };
  try {
    await Promise.all([
      page.waitForResponse(response => response.url().includes("/api/v1/library/title?") && response.ok()),
      tap(movie),
    ]);
    await page.mouse.move(180, 550);
    await page.mouse.wheel(0, 420);
    await tap(page.getByRole("button", { name: "File actions" }));
    await tap(page.getByRole("menuitem", { name: "File information" }));
    await tap(page.getByRole("button", { name: "Back to files" }));
    await page.waitForTimeout(1000);
    await tap(page.getByRole("button", { name: "Open navigation" }).first());
    await page.waitForTimeout(1000);
    await tap(page.getByRole("button", { name: /Queue · 0/ }).first());
    await page.getByRole("radio", { name: "History" }).waitFor();
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.getByRole("button", { name: "Collapse sidebar" }).waitFor();
    const renderer = await page.locator("canvas[data-rune-canvas]").first().evaluate(
      canvas => canvas.hasAttribute("data-rune-cpu") ? "CPU fallback" : "WebGPU");
    console.log(`Queue still visible after resizing. Renderer: ${renderer}.`);
    assert.deepEqual(errors, []);
  } catch (error) {
    console.error(await page.locator("body").ariaSnapshot());
    console.error(errors);
    throw error;
  }
} finally {
  await browser.close();
}
