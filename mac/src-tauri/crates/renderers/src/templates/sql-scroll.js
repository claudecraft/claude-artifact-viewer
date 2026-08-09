  // Track what's under the top edge so the index shows where you are, not
  // only where you can go. Guarded: without it, jumping still works.
  //
  // Last-target-past-the-line rather than IntersectionObserver: batches and
  // their steps are nested, so a tall batch overlaps the top band the whole
  // way down and "is intersecting" can't distinguish it from the step being
  // read. Document order gives monotonically increasing tops, so the last
  // one past the line is unambiguous.
  try {
    const idx = document.getElementById('idx');
    const links = new Map(
      [...document.querySelectorAll('#idx a')].map(a => [a.dataset.for, a]));
    const targets = [...document.querySelectorAll('section.batch, .step')];

    if (idx && links.size && targets.length) {
      let active = null, trail = null, queued = false;

      const update = () => {
        queued = false;
        let cur = targets[0];
        for (const t of targets) {
          if (t.getBoundingClientRect().top <= 64) cur = t; else break;
        }

        const a = links.get(cur.id);
        if (!a || a === active) return;
        active?.classList.remove('on');
        trail?.classList.remove('trail');
        a.classList.add('on');
        active = a;

        const section = cur.closest('section.batch');
        trail = section && section !== cur ? links.get(section.id) : null;
        trail?.classList.add('trail');

        // Keep the active entry visible in a long index. Setting scrollTop
        // directly, not scrollIntoView: that scrolls ancestors too, and with
        // smooth scrolling it fights the page scroll that triggered this.
        const top = a.offsetTop, bottom = top + a.offsetHeight;
        if (top < idx.scrollTop + 24 || bottom > idx.scrollTop + idx.clientHeight - 8) {
          idx.scrollTop = Math.max(0, top - idx.clientHeight / 2);
        }
      };

      addEventListener('scroll',
        () => { if (!queued) { queued = true; requestAnimationFrame(update); } },
        { passive: true });
      update();
    }
  } catch (e) { /* no position tracking; the index still jumps */ }

  if (window.__TAURI__) window.__TAURI__.event.emit('render-done'); else if (window.chrome && chrome.webview) chrome.webview.postMessage('render-done');
