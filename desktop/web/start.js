import init from "./app.js";

const standalone = window.navigator.standalone === true
  || window.matchMedia("(display-mode: standalone), (display-mode: window-controls-overlay), (display-mode: minimal-ui)").matches;
window.__MEDIA_MANAGER_STANDALONE__ = standalone;
if (standalone) document.documentElement.classList.add("pwa-standalone");

const status = document.querySelector("#status");

try {
  await init();
  status.remove();
} catch (error) {
  status.firstChild.textContent = "Could not start Media Manager. ";
  console.error(error);
}
