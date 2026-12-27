// Installed before the page's scripts. Only the main frame is bound at commit.
(function (window) {
  "use strict";
  if (window !== window.top) return;
  const send = SEND_TO_HOST;
  const address = /^https?:$/.test(window.location.protocol)
    ? window.origin : window.location.href.split("#")[0];
  let key;
  const waiting = [];
  const api = {
    onmessage: null,
    postMessage(message) {
      const text = String(message);
      if (key === undefined) waiting.push(text);
      else send(key + text);
    },
  };
  Object.defineProperties(window, {
    aluminium: { value: api },
    __aluminiumDocument: { get: () => key },
    __aluminiumBind: { value(id, expected) {
      // Reserve the empty transport string for the start announcement.
      key = id && address === expected ? id : "!";
      for (const text of waiting) send(key + text);
      waiting.length = 0;
    }},
    __aluminiumReceive: { value(message) {
      /*RECEIVED*/
      if (typeof api.onmessage === "function") api.onmessage(message);
    }},
  });
  // A split response can commit before the document-start script runs.
  send("");
})(this);
