// The lower-bound chart, the memory-estimate chart and the stacked-table labels. Strings come
// from window.T, which each language page defines before loading this file.
{
  const T = window.T, L = window.LEVELS || [];
  const esc = s => String(s).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const num = (v, d = 0) => v.toLocaleString(T.loc, {maximumFractionDigits: d});
  const pct = o => Math.round(100 * o.lb / o.k);
  const sig2 = v => Number(v.toPrecision(2));
  const PIB = 2 ** 20;   // GiB in a PiB

  function mem(g) {
    if (g == null) return '?';
    if (g >= PIB) return '> 1 PB';
    if (g >= 1024) return '~' + num(sig2(g / 1024), 1) + ' TB';
    return '~' + num(sig2(g), 1) + ' GB';
  }
  function dur(min) {
    if (min == null) return '?';
    if (min < 90) return '~' + num(Math.round(min)) + ' min';
    const h = min / 60; if (h < 48) return '~' + num(sig2(h), 1) + ' h';
    const d = h / 24; if (d < 365) return '~' + num(Math.round(d)) + ' ' + T.days;
    const y = d / 365; if (y < 100) return '~' + num(Math.round(y)) + ' ' + T.years;
    return '> 100 ' + T.years;
  }

  // a row chart with its own tooltip
  function chart(box, tip, rows, bar, label, info) {
    box.innerHTML = rows.map((o, j) => `<div class="row" tabindex="0" data-j="${j}">` +
      `<span class="nm">${esc(o.n)}</span>` +
      `<span class="tr"><span class="br" style="${bar(o)}"></span></span>` +
      `<span class="vl">${label(o)}</span></div>`).join('');
    const show = e => {
      const r = e.target.closest('.row'); if (!r) { tip.style.display = 'none'; return; }
      tip.innerHTML = info(rows[+r.dataset.j]); tip.style.display = 'block';
      const b = box.getBoundingClientRect(), rb = r.getBoundingClientRect();
      tip.style.left = Math.max(0, Math.min(b.width - tip.offsetWidth - 4, 120)) + 'px';
      let y = rb.top - b.top - tip.offsetHeight - 6; if (y < 0) y = rb.bottom - b.top + 6;
      tip.style.top = y + 'px';
    };
    if (!box.dataset.bound) {
      box.dataset.bound = 1;
      box.addEventListener('mouseover', show); box.addEventListener('focusin', show);
      box.addEventListener('mouseleave', () => tip.style.display = 'none');
      box.addEventListener('focusout', () => tip.style.display = 'none');
    }
  }

  // 1. the proven lower bound as a share of the shortest known solution
  const bars = document.getElementById('bars');
  if (bars) {
    const draw = order => {
      const rows = L.map((o, i) => ({...o, i}));
      if (order === 'bound') rows.sort((a, b) => pct(b) - pct(a) || a.i - b.i);
      chart(bars, document.getElementById('tip'), rows,
        o => `width:${pct(o)}%;background:${o.p ? 'var(--s1)' : 'var(--s2)'}`,
        o => pct(o) + ' %',
        o => `<b>${esc(o.n)}</b> · ${esc(o.b)}<br>${T.known}: ${o.k} · ${T.bound}: ${o.lb || '–'}<br>` +
             `${o.p ? T.proven : T.open} · ${o.w}×${o.h}, ${o.i} ${T.items}<br>` +
             `${T.run}: ${num(o.st / 1e6)} ${T.mstates}, ${mem(o.gb)}, ${dur(o.sec / 60)}`);
    };
    draw('bound');
    for (const b of document.querySelectorAll('#bound-seg button')) b.addEventListener('click', () => {
      for (const o of document.querySelectorAll('#bound-seg button')) o.setAttribute('aria-pressed', o === b);
      draw(b.dataset.order);
    });
    const tb = document.getElementById('bound-table');
    if (tb) tb.innerHTML = L.map(o => `<tr><td>${esc(o.n)}</td><td>${esc(o.b)}</td>` +
      `<td class="n">${o.k}</td><td class="n">${o.lb || '–'}</td><td class="n">${pct(o)} %</td>` +
      `<td>${o.p ? T.proven : T.open}</td></tr>`).join('');
  }

  // 2. estimated memory to finish, log scale from 1 GB to 1 PB
  const est = document.getElementById('est');
  if (est) {
    const rows = L.filter(o => !o.p).sort((a, b) => (a.em ?? 1e99) - (b.em ?? 1e99));
    const x = g => Math.max(1.5, Math.min(100, 100 * Math.log2(Math.max(g, 1)) / 20));
    // the levels beyond a petabyte collapse into one summary row (all of them are in the table)
    const far = rows.filter(o => o.em == null || o.em >= PIB);
    const shown = rows.filter(o => !far.includes(o));
    if (far.length) shown.push({n: T.more.replace('{n}', far.length), em: PIB, far});
    chart(est, document.getElementById('est-tip'), shown,
      o => `width:${o.em == null ? 0 : x(o.em)}%;background:var(--s2)`,
      o => mem(o.em),
      o => o.far ? `<b>${esc(o.n)}</b> · > 1 PB<br>${o.far.map(f => esc(f.n)).join(', ')}` :
           `<b>${esc(o.n)}</b> · ${T.known} ${o.k}, ${T.bound} ${o.lb}<br>` +
           `${T.growth}: ×${num(o.g ?? 0, 3)} ${T.perMove}<br>` +
           `${T.need}: ${mem(o.em)}, ${dur(o.et)}`);
    const tb = document.getElementById('est-table');
    if (tb) tb.innerHTML = rows.map(o => `<tr><td>${esc(o.n)}</td><td class="n">${o.lb}</td><td class="n">${o.k}</td>` +
      `<td class="n">${o.g ? num(o.g, 3) : '?'}</td><td class="n">${mem(o.em)}</td><td class="n">${dur(o.et)}</td></tr>`).join('');
  }

  // label the cells of .stack tables for the narrow layout
  for (const c of document.querySelectorAll('.stack td')) {
    let i = 0, p = c; while ((p = p.previousElementSibling)) i += p.colSpan;
    const h = c.closest('table').rows[0].cells[i]; if (h) c.dataset.l = h.textContent;
  }
}
