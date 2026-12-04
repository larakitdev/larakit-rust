// Plain JavaScript: no build step. React comes from the panel.
export default function ({ React, column, field, widget, page, bar, api }) {
  const h = React.createElement;
  const stars = (n, max) => '★'.repeat(n) + '☆'.repeat(Math.max(0, max - n));
  const count = (v, max) => Math.min(max, Math.max(0, Math.round(Number(v) || 0)));

  column('stars', ({ value, props }) => {
    const max = props.max ?? 5, n = count(value, max);
    return h('span', { className: 'stars', role: 'img', 'aria-label': `${n} / ${max}` }, stars(n, max));
  });

  field('stars', ({ id, value, onChange, invalid, describedBy, props }) => {
    const max = props.max ?? 5;
    return h('div', { className: 'stars-field' }, h('input', { id, className: 'stars', type: 'range', min: 0, max, step: 1, value: value || 0,
      'aria-invalid': invalid, 'aria-describedby': describedBy, 'aria-valuetext': `${count(value, max)} / ${max}`,
      onChange: (e) => onChange(e.target.value) }), h('output', { htmlFor: id, 'aria-hidden': true }, h('span', { className: 'stars' }, stars(count(value, max), max)), ` ${count(value, max)} / ${max}`));
  });

  widget('average', ({ data }) => h('p', { className: 'stars stars-big' },
    stars(count(data.average, data.max), data.max), ' ', h('span', null, Number(data.average).toFixed(1))));

  // A button in the topbar.
  bar('ratings', () => h('a', { className: 'tool', href: '#/stars/ratings', title: 'Ratings', 'aria-label': 'Ratings' }, h('span', { 'aria-hidden': true }, '★')));

  // #/stars/ratings, and #/stars/ratings/about below it.
  page('ratings', ({ data, path, href, reload }) => {
    const [answer, setAnswer] = React.useState('');
    React.useEffect(() => {
      if (path !== 'about') return;
      const stop = new AbortController();
      api('/about', { signal: stop.signal }).then((r) => setAnswer(`Plugin: ${r.name}`), (e) => stop.signal.aborted || setAnswer(e.message));
      return () => stop.abort();
    }, [path]);
    if (path === 'about') return h('div', { className: 'surface stars-page' }, h('p', null, answer || 'Loading…'), h('a', { href: href() }, 'Back'));
    return h('div', { className: 'surface stars-page' },
      h('p', { className: 'stars stars-big' }, stars(count(data.average, data.max), data.max), ' ', h('span', null, Number(data.average).toFixed(1))),
      h('button', { className: 'btn', onClick: reload }, 'Reload'),
      h('button', { className: 'btn', onClick: () => api('/thanks', { method: 'POST', body: { stars: 5 } }).then((r) => setAnswer(r.message), (e) => setAnswer(e.message)) }, 'Say thanks'),
      h('a', { href: href('about') }, 'About'),
      h('p', { role: 'status' }, answer));
  });
}
