// Installed alongside the page API, before any page script.
if (window === window.top) {
  window.chrome.webview.addEventListener("message", ({ data }) => {
    if (!Array.isArray(data) || data.length !== 3) return;
    const [kind, key, value] = data;
    if (kind === "bind") {
      window.__aluminiumBind(key, value);
    } else if (kind === "deliver" && key && key === window.__aluminiumDocument) {
      window.__aluminiumReceive(value);
    }
  });
}
