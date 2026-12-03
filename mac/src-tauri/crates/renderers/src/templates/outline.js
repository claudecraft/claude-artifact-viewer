// Markdown outline behaviour: a port of Renderers.OutlineJs (Windows).
// Clicks scroll from script, not href="#id": the page's <base> points at the
// watch folder, so a fragment link would navigate there instead.
  try {
    const idx = document.getElementById('idx');
    const links = new Map([...document.querySelectorAll('#idx a')].map(a => [a.dataset.for, a]));
    const targets = [...document.querySelectorAll('main h1, main h2, main h3, main h4, main h5, main h6')]
      .filter(h => links.has(h.id));

    if (idx && links.size && targets.length) {
      let lit = null;
      const jump = a => {
        const el = document.getElementById(a.dataset.for);
        if (!el) return;
        el.scrollIntoView({ behavior: 'smooth', block: 'start' });
        lit?.classList.remove('av-outline-target');
        el.classList.add('av-outline-target');
        lit = el;
      };
      idx.addEventListener('click', e => {
        const a = e.target.closest('a[data-for]');
        if (a) { e.preventDefault(); jump(a); }
      });
      idx.addEventListener('keydown', e => {
        if (e.key !== 'Enter' && e.key !== ' ') return;
        const a = e.target.closest('a[data-for]');
        if (a) { e.preventDefault(); jump(a); }
      });

      // Last-heading-past-the-line rather than IntersectionObserver, matching the
      // SQL index: document order gives monotonically increasing tops, so the last
      // one above the line is unambiguous even with sections nested inside sections.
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

        trail = a.dataset.parent ? links.get(a.dataset.parent) : null;
        trail?.classList.add('trail');

        // Keep the active entry visible in a long outline. scrollTop directly, not
        // scrollIntoView: that scrolls ancestors too and fights the page scroll
        // that triggered this.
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
  } catch (e) { /* no outline behaviour; the document still reads */ }
