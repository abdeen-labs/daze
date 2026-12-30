// Shared sample week, layout math, icons, and control markup. Each direction supplies its own
// look and page structure.
const CALS = [
  ['work', 'Work'], ['home', 'Home'], ['family', 'Family'], ['training', 'Training'],
  ['holidays', 'US Holidays'], ['league', 'Soccer League'], ['design', 'Design Team'],
];
const CAL = Object.fromEntries(CALS);
const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const DATES = [10, 11, 12, 13, 14, 15, 16];
const TODAY = 3, NOW = 10 + 40 / 60;

// [day, start, end, title, calendar, state, place]. States: '' (going), ask, no, free.
const EV = [
  [0, 11, 13, 'Brunch at Mom’s', 'family', ''],
  [1, 9.5, 9.75, 'Team standup', 'work', ''],
  [1, 11, 12, 'Hiring sync', 'work', ''],
  [1, 14, 14.5, 'One-on-one', 'work', ''],
  [2, 10, 11.5, 'Writing block', 'work', 'free'],
  [2, 17, 17.75, 'Swim lesson', 'training', ''],
  [3, 9.5, 9.75, 'Team standup', 'work', ''],
  [3, 10, 11.5, 'Roadmap review', 'work', '', 'Room 4B'],
  [3, 10.5, 11.5, 'Interview: designer', 'work', 'ask'],
  [3, 11, 11.75, 'Dentist', 'home', '', 'Harbor Dental'],
  [3, 12.5, 13.5, 'Lunch with Priya', 'work', '', 'Corner Café'],
  [3, 14, 15, 'Launch readiness check', 'work', 'ask'],
  [3, 14, 14.5, 'Budget sync', 'work', 'no'],
  [3, 15.25, 15.75, 'Pick up Sam', 'family', ''],
  [3, 16, 17, 'Design critique', 'design', 'ask', 'Studio 2'],
  [3, 18.5, 20, 'Pasta night', 'home', ''],
  [4, 9, 10, 'All hands', 'work', ''],
  [4, 13, 16, 'Quarterly planning', 'work', '', 'Room 2A'],
  [4, 19, 21, 'Book club', 'home', 'free'],
  [5, 9.5, 9.75, 'Team standup', 'work', ''],
  [5, 11, 12, 'Demo hour', 'design', ''],
  [5, 18, 19, 'Parent-teacher night', 'family', ''],
  [6, 10, 11.5, 'Under-10 practice', 'league', '', 'Field 3'],
].map(([day, s, e, title, cal, state, place], id) => ({ id, day, s, e, title, cal, state, place }));

// [title, calendar, first day, last day, row]
const ALLDAY = [
  ['Release week', 'work', 1, 5, 1],
  ['Conference', 'design', 1, 2, 2],
  ['Grandma visiting', 'family', 3, 6, 2],
];

const t = h => `${String(Math.floor(h)).padStart(2, '0')}:${String(Math.round((h % 1) * 60)).padStart(2, '0')}`;
const span = e => `${t(e.s)} – ${t(e.e)}`;
const map = (list, f) => list.map(f).join('');
const range = (a, b) => Array.from({ length: b - a }, (_, i) => a + i);

// Splits overlapping events into side-by-side columns; an event widens over empty columns.
function lay(day) {
  const list = EV.filter(e => e.day === day).map(e => ({ ...e }));
  let group = [], end = -1;
  const close = () => {
    const cols = Math.max(0, ...group.map(e => e.col + 1));
    group.forEach(e => {
      e.cols = cols; e.wide = 1;
      while (e.col + e.wide < cols && !group.some(o => o.col === e.col + e.wide && o.s < e.e && o.e > e.s)) e.wide++;
    });
    group = [];
  };
  list.forEach(e => {
    if (e.s >= end) close();
    e.col = 0;
    while (group.some(o => o.col === e.col && o.e > e.s)) e.col++;
    group.push(e); end = Math.max(end, e.e);
  });
  close();
  return list;
}

// Timed events for one day, placed in an `hh`-points-per-hour column that starts at `from`.
function blocks(day, { from, hh, gap = 2, line = 15, pad = 5, selected = -1, to = 24, extra = '' }) {
  return map(lay(day).filter(e => e.s >= from && e.s < to), e => {
    const h = Math.max((e.e - e.s) * hh - gap, line + 4), lines = Math.max(1, Math.floor((h - pad * 2 + 2) / line));
    const one = lines === 1, w = 100 / e.cols;
    const more = lines >= 3 && e.cols < 3 || lines === 2 && e.cols === 1 && e.title.length < 17;
    return `<div class="ev c-${e.cal} s-${e.state || 'yes'}${one ? ' one' : ''}${e.cols > 2 ? ' tight' : ''}${e.e <= NOW && day <= TODAY || day < TODAY ? ' past' : ''}${e.id === selected ? ' sel' : ''}"
      style="top:${(e.s - from) * hh}px;height:${h}px;left:${e.col * w}%;width:calc(${w * e.wide}% - ${gap}px);${one ? 'padding-block:0;line-height:' + h + 'px' : ''}">
      <b style="-webkit-line-clamp:${more ? lines - 1 : lines}">${e.title}</b>${more ? `<span>${span(e)}</span>` : ''}${lines >= 4 && e.place && more ? `<span>${e.place}</span>` : ''}</div>`;
  }) + extra;
}

const bars = () => map(ALLDAY, ([title, cal, a, b, row]) =>
  `<div class="bar c-${cal}${b === 6 ? ' on' : ''}" style="grid-column:${a + 2}/${b + 3};grid-row:${row}">${title}</div>`);

const P = {
  left: 'M10 3 5 8l5 5', right: 'm6 3 5 5-5 5', down: 'm3.5 6 4.5 4.5L12.5 6', plus: 'M8 2.5v11M2.5 8h11',
  grow: 'M9.500 2.500h4v4M13.500 2.500 9 7M6.500 13.500h-4v-4M2.500 13.500 7 9', shrink: 'M13 7H9V3M9 7l4.500-4.500M3 9h4v4M7 9l-4.500 4.500',
  close: 'm3.5 3.5 9 9m0-9-9 9', check: 'm3 8.5 3.5 3.5L13 4.5', search: 'M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9Zm3.3 7.8 3.2 3.2',
  pin: 'M8 14.2S3.5 10 3.5 6.5a4.5 4.5 0 0 1 9 0C12.500 10 8 14.2 8 14.2ZM8 5v3', video: 'M2 4h8.500v8H2zM10.5 7l3.500-2.200v6.400L10.500 9',
  repeat: 'M3 7.500V5h9.500M10.500 2.500 13 5l-2.500 2.500M13 8.500V11H3.500M5.500 8.500 3 11l2.500 2.500', bell: 'M3 11.500h10L11.800 9.500V7a3.800 3.800 0 0 0-7.600 0v2.500zM6.500 13.800h3',
  people: 'M6 3a2.300 2.300 0 1 0 0 4.600A2.300 2.300 0 0 0 6 3ZM1.800 13c0-2.500 1.800-4 4.200-4s4.200 1.500 4.200 4M10.800 3.300a2.200 2.200 0 0 1 0 4M12 9.300c1.500.5 2.300 1.800 2.300 3.700',
  clip: 'M12.500 7 7.700 11.900a2.600 2.600 0 0 1-3.700-3.700L9 3.200a1.800 1.800 0 0 1 2.500 2.500L6.600 10.600', gear: 'M2 5h7M13 5h1M2 11h1M7 11h7M11 3.200v3.600M5 9.200v3.600',
  day: 'M3 3h10v10H3z', three: 'M2.500 3v10M6.200 3v10M9.900 3v10M13.500 3v10', month: 'M2.500 3h11v10h-11zM2.500 6.300h11M2.500 9.600h11M6.200 3v10M9.900 3v10', list: 'M2.500 4h11M2.500 8h11M2.500 12h7',
  more: 'M3.500 8h.01M8 8h.01M12.500 8h.01', clock: 'M8 2.300a5.700 5.700 0 1 0 0 11.400A5.700 5.700 0 0 0 8 2.300ZM8 5v3.200l2.200 1.300', lock: 'M4 7.500h8V13H4zM5.700 7.500V5.300a2.300 2.300 0 0 1 4.600 0v2.200',
};
const ic = (name, size = 16) => `<svg class="ic" width="${size}" height="${size}" viewBox="0 0 16 16" aria-hidden="true"><path d="${P[name]}"/></svg>`;
const lights = '<div class="lights"><i></i><i></i><i></i></div>';
const btn = (kind, label, icon) => `<button class="btn ${kind}">${icon ? ic(icon) : ''}${label ? `<span>${label}</span>` : ''}</button>`;
const seg = (items, on) => `<div class="seg">${map(items, x => `<button class="${x === on ? 'on' : ''}">${x}</button>`)}</div>`;
const tog = on => `<span class="tog${on ? ' on' : ''}"><i></i></span>`;
const chk = on => `<span class="chk${on ? ' on' : ''}">${on ? ic('check', 12) : ''}</span>`;
const sw = cal => `<i class="sw c-${cal}"></i>`;

const calendarMenu = (picked = 'design', hover = 'home') => `<div class="menu">${map(CALS.filter(c => !['holidays', 'league'].includes(c[0])),
  ([id, name]) => `<div class="mi${id === hover ? ' hov' : ''}${id === picked ? ' on' : ''}">${sw(id)}<span>${name}</span>${id === picked ? ic('check') : ''}</div>`)}</div>`;
const actionMenu = () => `<div class="menu acts"><div class="mi hov"><span>Edit</span><kbd>⌘E</kbd></div><div class="mi"><span>Duplicate</span><kbd>⌘D</kbd></div><div class="mi"><span>Move to calendar</span>${ic('right', 12)}</div><div class="mi"><span>Copy link</span></div><hr><div class="mi bad"><span>Delete</span><kbd>⌫</kbd></div></div>`;

// January 2027, Sunday first. `week` marks the visible week, `pick` the chosen day.
function month({ pick = 13, week = false, rows = 6, cell = d => '' } = {}) {
  const start = -4;
  return `<div class="mo">${map([...'SMTWTFS'], d => `<em>${d}</em>`)}${map(range(0, rows * 7), i => {
    const n = start + i - 0, out = n < 1 || n > 31, d = n < 1 ? n + 31 : n > 31 ? n - 31 : n;
    return `<div class="d${out ? ' out' : ''}${!out && d === 13 ? ' today' : ''}${!out && d === pick ? ' pick' : ''}${week && !out && d >= 10 && d <= 16 ? ' wk' : ''}"><u>${d}</u>${cell(n, out)}</div>`;
  })}</div>`;
}
const datePicker = pick => `<div class="dp"><header><b>January 2027</b><span>${btn('icon', '', 'left')}${btn('icon', '', 'right')}</span></header>${month({ pick, rows: 6 })}</div>`;

// Calendars that have something on a given day of January, for month cells.
function dots(n) {
  const list = [], wd = (n + 4 + 70) % 7;
  if (n >= 11 && n <= 15) list.push('work');
  if (n >= 13 && n <= 21) list.push('family');
  if ([1, 3, 5].includes(wd)) list.push('work');
  if ([2, 4].includes(wd)) list.push('training');
  if (wd === 4) list.push('home');
  if (wd === 6) list.push('league');
  if ([1, 18].includes(n)) list.unshift('holidays');
  if ([6, 13, 20, 27].includes(n)) list.push('design');
  if ([9, 17, 24, 13].includes(n)) list.push('home');
  return list.slice(0, 4);
}

// The control sheet. `time` is the direction's own time picker.
const controls = time => `<div class="sheet">
  <section><h3>Buttons</h3><div class="row">${btn('pri', 'New event', 'plus')}${btn('sec', 'Today')}${btn('quiet', 'Cancel')}</div>
    <div class="row">${btn('pri hov', 'Hover')}${btn('sec hov', 'Hover')}${btn('pri off', 'Disabled')}</div>
    <div class="row">${btn('bad', 'Delete')}${btn('icon', '', 'left')}${btn('icon', '', 'right')}${btn('icon hov', '', 'search')}${btn('icon', '', 'more')}</div></section>
  <section><h3>Switchers</h3><div class="row">${seg(['Day', 'Week', 'Month'], 'Week')}</div><div class="row">${seg(['Yes', 'Maybe', 'No'], 'Maybe')}</div>
    <div class="row state"><label>${tog(true)}All day</label><label>${tog(false)}Email guests</label></div>
    <div class="row state"><label>${chk(true)}Optional</label><label>${chk(false)}Private</label></div></section>
  <section><h3>Fields</h3><div class="field"><span>Location</span></div><div class="field foc"><b>Studio 2</b><i class="caret"></i></div><div class="field err"><b>priya@example</b></div><p class="note">This isn’t a complete email address.</p>
    <div class="row"><button class="pop">${sw('design')}<span>Design Team</span>${ic('down', 12)}</button></div></section>
  <section><h3>Menus</h3><div class="pair">${calendarMenu()}${actionMenu()}</div></section>
  <section><h3>Date picker</h3>${datePicker(14)}</section>
  <section><h3>Time picker</h3>${time}</section></div>`;

const statusBar = () => `<div class="status"><span>10:40</span><i class="island"></i><span class="sig"><svg width="66" height="14" viewBox="0 0 66 14"><path d="M0 9h3v4H0zM5 6.500h3V13H5zM10 4h3v9h-3zM15 1h3v12h-3z"/><path d="M24 4.500a9.500 9.500 0 0 1 13 0l-1.700 1.900a7 7 0 0 0-9.600 0zM27 8a5.200 5.200 0 0 1 7 0l-3.500 4z"/><rect x="43" y="1.500" width="20" height="11" rx="3"/><rect x="64" y="5" width="1.800" height="4" rx=".9"/></svg></span></div>`;
const phone = (inner, cls = '') => `<div class="phone ${cls}">${statusBar()}${inner}<i class="homebar"></i></div>`;
const stage = (id, inner, cls = '') => `<div class="stage ${cls}" id="${id}">${inner}</div>`;
