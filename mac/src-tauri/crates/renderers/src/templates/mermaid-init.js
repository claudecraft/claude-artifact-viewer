  // Everything inside one guarded block: whatever fails, 'render-done' must
  // still fire or a PDF export sits waiting on it.
  (async () => {
    try {
      document.querySelectorAll('pre code:not(.language-mermaid)').forEach(el => hljs.highlightElement(el));
    } catch (err) { /* unhighlighted code is still readable */ }

    try {
      // Markdig's diagram extension emitted <div class="mermaid">; plain
      // renderers (comrak included) emit <pre><code class="language-mermaid">.
      // Normalize the latter, then run over both.
      document.querySelectorAll('pre > code.language-mermaid').forEach(code => {
        const div = document.createElement('div');
        div.className = 'mermaid';
        div.textContent = code.textContent;
        code.parentElement.replaceWith(div);
      });
      if (document.querySelector('.mermaid')) {
        // The vendored bundle assigns globalThis.mermaid on load
        mermaid.initialize({ startOnLoad: false, theme: 'dark' });
        await mermaid.run();
      }
    } catch (err) {
      const banner = document.createElement('div');
      banner.style.cssText = 'background:#5a1d1d;color:#ffb3b3;padding:10px 16px;border-radius:8px;margin:12px 0;font-family:monospace;white-space:pre-wrap;';
      banner.textContent = 'mermaid failed: ' + (err && err.message ? err.message : err);
      document.body.prepend(banner);
    }

    // Tells the host that highlighting and diagrams are done, so a PDF export
    // doesn't print half-rendered content.
    if (window.__TAURI__) window.__TAURI__.event.emit('render-done'); else if (window.chrome && chrome.webview) chrome.webview.postMessage('render-done');
  })();
