import init from "./app.js";

const status = document.querySelector("#status");

try {
  await init();
  status.remove();
} catch (error) {
  status.firstChild.textContent = "Could not start Media Manager. ";
  console.error(error);
}
