'use strict';
const $ = (selector, root = document) => root.querySelector(selector);
const root = document.documentElement;
const ask = (cmd, more = {}) => window.ipc.postMessage(JSON.stringify({ cmd, ...more }));
const still = () => S?.calm || matchMedia('(prefers-reduced-motion: reduce)').matches;

/* ---------- Words ---------- */

/** The text in the language of the user; {0}, {1} are filled in. */
function t(english, ...values) {
	const text = S?.language === 'pl' ? POLISH[english] ?? (missing.add(english), english) : english;
	return text.replace(/\{(\d)\}/g, (_, i) => values[i]);
}
const missing = new Set();
/** "1 clip", "3 clips"; Polish has one more form. */
function count(n, [one, many], [jeden, kilka, wiele]) {
	if (S?.language !== 'pl') return `${n} ${n === 1 ? one : many}`;
	const last = n % 10, teen = n % 100 > 10 && n % 100 < 20;
	return `${n} ${n === 1 ? jeden : last > 1 && last < 5 && !teen ? kilka : wiele}`;
}
const files = n => count(n, ['file', 'files'], ['plik', 'pliki', 'plików']);
const place = () => S?.language === 'pl' ? 'pl-PL' : 'en-GB';
const clock = s => {
	s = Math.max(0, Math.round(s));
	const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, two = n => String(n).padStart(2, '0');
	return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`;
};
const size = bytes => bytes < 1e6 ? `${Math.max(1, Math.round(bytes / 1e3))} KB` : bytes < 1e9 ? `${Math.round(bytes / 1e6)} MB` : `${(bytes / 1e9).toLocaleString(place(), { maximumFractionDigits: 1 })} GB`;
const span = s => s < 60 ? `${s} s` : s % 60 ? `${Math.floor(s / 60)} min ${s % 60} s` : `${s / 60} min`;

/* ---------- Small parts ---------- */

/** Makes an element: el('b.name', { onclick }, 'text', child). */
function el(what, props = {}, ...children) {
	const [tag, ...classes] = what.split('.');
	const node = document.createElement(tag);
	if (classes.length) node.className = classes.join(' ');
	for (const [name, value] of Object.entries(props)) {
		if (name.startsWith('--')) node.style.setProperty(name, value);
		else if (name in node) node[name] = value;
		else if (value !== false && value != null) node.setAttribute(name, value);
	}
	node.append(...children.flat().filter(c => c != null && c !== false));
	return node;
}
function svg(inside, box = '0 0 24 24', name = '') {
	const node = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
	node.setAttribute('viewBox', box);
	if (name) node.setAttribute('class', name);
	node.innerHTML = inside;
	return node;
}
function icon(name) {
	const node = svg(`<use href="#i-${name}"/>`, '0 0 24 24', `i-${name}`);
	node.removeAttribute('viewBox');
	return node;
}
const square = (picture, name, onclick, more = {}) => el('button.act.square', { 'data-tip': name, 'aria-label': name, onclick, ...more }, icon(picture));

let S = null; // settings
let around = { monitors: [], encoders: null, taken: [], mics: null, apps: null, programs: null };
let disk = { files: [], albums: [], free: 0, total: 0 };
let state = { live: false, buffered: 0, game: null, waiting: false, recording: null };
let view = 'library', kind = 'all', words = '';
let only = null; // { game } or { album }: what the library is narrowed to
let playing = null; // the file in the player
let quiet = false; // the player makes no sound; the copy keeps its own volume

/* ---------- The bar ---------- */

const PLACES = [['library', 'Library'], ['games', 'Games'], ['albums', 'Albums'], ['settings', 'Settings']];
const RING = 2 * Math.PI * 14;
const named = text => el('span.name', {}, el('b', {}, text));

function buildBar() {
	$('#places').replaceChildren(...PLACES.map(([id, name]) =>
		el('button', { 'data-view': id, 'data-tip': t(name), 'aria-label': t(name), onclick: () => visit(id) }, icon(id), named(t(name)))));
	$('#actions').replaceChildren(
		...(S.clipping ? S.clips : []).map((clip, i) => {
			const name = t('Save the last {0}', span(clip.seconds));
			const short = clip.seconds < 60 ? clip.seconds : `${+(clip.seconds / 60).toFixed(1)}m`;
			return el('button.clip', { 'data-tip': name, 'data-key': clip.key?.label, 'aria-label': name, 'data-seconds': clip.seconds, onclick: () => ask('clip', { seconds: clip.seconds }) },
				svg(`<circle cx="16" cy="16" r="14"/><circle class="full" cx="16" cy="16" r="14" stroke-dasharray="${RING}" stroke-dashoffset="${RING}"/><text x="16" y="16">${short}</text>`, '0 0 32 32'),
				!i && named(t('Save clip')));
		}),
		el('button', { id: 'record', 'data-key': S.record_key?.label, onclick: () => ask('record') }, el('i'), el('output', { hidden: true }), named('')),
		el('button', { id: 'shot', 'data-tip': t('Screenshot'), 'data-key': S.screenshot_key?.label, 'aria-label': t('Screenshot'), onclick: () => ask('screenshot') }, icon('camera'), named(t('Screenshot'))));
	const fold = t(S.names ? 'Show icons only' : 'Show names');
	$('#unfold').replaceChildren(icon(S.names ? 'fold' : 'unfold'));
	$('#unfold').dataset.tip = fold;
	$('#unfold').ariaLabel = fold;
	$('#unfold').ariaExpanded = String(S.names);
	showPlace();
	showBar();
}
$('#unfold').onclick = () => set({ names: !S.names });

function showPlace() {
	const at = view === 'player' ? 'library' : view;
	for (const button of $('#places').children) button.ariaCurrent = button.dataset.view === at ? 'page' : 'false';
}
function showBar() {
	const { live, buffered, recording, problem, game, waiting } = state;
	const text = !S ? '' : waiting ? t('Waiting for a game') : live && game ? S.capture === 'screen' ? t('Whole screen: {0}', game) : game : live ? t('Whole screen') : S.clipping ? t('Starting') : t('Clips are off');
	const status = $('#status');
	status.className = waiting ? 'waiting' : live ? 'live' : '';
	status.dataset.tip = waiting ? t('Klips waits for a game. You can change this in Settings.') : live ? t('Recording: {0}', text) : text;
	if ($('b', status).textContent !== text) $('b', status).textContent = text;
	$('#problem').textContent = problem ?? '';
	$('#problem').hidden = !problem;

	const record = $('#record'), name = t(recording != null ? 'Stop' : 'Record');
	if (record) {
		record.classList.toggle('on', recording != null);
		$('output', record).hidden = recording == null;
		$('output', record).textContent = clock(recording ?? 0);
		record.dataset.tip = record.ariaLabel = t(recording != null ? 'Stop recording' : 'Start a long recording');
		if ($('b', record).textContent !== name) $('b', record).textContent = name;
	}
	for (const button of document.querySelectorAll('#actions .clip')) {
		button.disabled = !live;
		const part = live ? Math.min(1, buffered / button.dataset.seconds) : 0;
		$('.full', button).style.strokeDashoffset = RING * (1 - part);
	}
	const meter = $('.meter i');
	if (meter) meter.style.transform = `scaleX(${Math.pow(state.mic_level / 255, .6)})`;
}

/* Names of the icons, shown under the pointer. */
const tip = $('#tip');
let tipWait, tipAway = 0;
function showTip(target) {
	clearTimeout(tipWait);
	if (!target?.dataset.tip) {
		if (tip.classList.contains('on')) tipAway = performance.now();
		return tip.classList.remove('on');
	}
	tipWait = setTimeout(() => {
		if (!target.isConnected) return;
		tip.replaceChildren(target.dataset.tip, ...(target.dataset.key ? [el('kbd', {}, target.dataset.key)] : []));
		const box = target.getBoundingClientRect(), wide = tip.offsetWidth, low = box.bottom + 40 > innerHeight;
		tip.style.left = `${Math.max(8, Math.min(innerWidth - wide - 8, box.left + box.width / 2 - wide / 2))}px`;
		tip.style.top = `${low ? box.top - tip.offsetHeight - 8 : box.bottom + 8}px`;
		tip.classList.add('on');
	}, performance.now() - tipAway < 300 ? 0 : 350);
}
addEventListener('pointerover', e => showTip(e.target.closest?.('[data-tip]')));
addEventListener('focusin', e => showTip(e.target.matches(':focus-visible') ? e.target.closest('[data-tip]') : null));
addEventListener('pointerdown', () => showTip(null), true);

/* ---------- Menus ---------- */

const menu = $('#menu');
let menuFrom = null;
/** Items are [icon, text, action, more] or null for a line. */
function openMenu(x, y, items, title) {
	if (menu.hidden) menuFrom = document.activeElement;
	menu.replaceChildren(...(title ? [el('p', {}, title)] : []), ...items.map(item => {
		if (!item) return el('hr');
		if (item instanceof Node) return item;
		const [picture, text, act, more = {}] = item;
		return el(`button${more.danger ? '.danger' : ''}`, { role: more.checked == null ? 'menuitem' : 'menuitemcheckbox', 'aria-checked': more.checked == null ? null : String(more.checked), onclick: () => { if (!more.stay) closeMenu(); act(); } },
			icon(more.checked === false ? 'none' : picture), el('span', {}, text), more.into && icon('next'));
	}));
	menu.hidden = false;
	const box = menu.getBoundingClientRect();
	menu.style.left = `${Math.max(8, Math.min(x, innerWidth - menu.offsetWidth - 8))}px`;
	menu.style.top = `${Math.max(8, Math.min(y, innerHeight - menu.offsetHeight - 8))}px`;
	if (!still()) menu.animate([{ opacity: 0, transform: 'translateY(-6px) scale(.98)' }, {}], { duration: 140, easing: 'ease-out' });
	showTip(null);
	$('button', menu)?.focus({ focusVisible: false });
	return box;
}
function closeMenu() {
	if (menu.hidden) return;
	menu.hidden = true;
	menuFrom?.focus?.({ preventScroll: true, focusVisible: false });
}
addEventListener('pointerdown', e => { if (!menu.contains(e.target)) closeMenu(); }, true);
addEventListener('blur', closeMenu);
addEventListener('resize', closeMenu);
menu.onkeydown = e => {
	const all = [...menu.querySelectorAll('button, input')], at = all.indexOf(document.activeElement);
	const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[e.key];
	if (e.key === 'Escape' || e.key === 'Tab') closeMenu();
	else if (to != null) all[(to + all.length) % all.length].focus();
	else return;
	e.preventDefault();
	e.stopPropagation();
};

function clipMenu(file, x, y) {
	const shot = file.kind === 'screenshot';
	openMenu(x, y, [
		[shot ? 'library' : 'scissors', t(shot ? 'Open' : 'Play and edit'), () => openPlayer(file)],
		['copy', t('Copy file'), () => ask('copy', { name: file.name })],
		!shot && ['link', linkName(file), () => makeLink(file)],
		!!file.link && ['x', t('Delete link'), () => ask('unlink', { name: file.name })],
		null,
		['albums', t('Add to album'), () => albumMenu(file, x, y), { stay: true, into: true }],
		['games', t('Change game'), () => gameMenu(file, x, y), { stay: true, into: true }],
		['pencil', t('Rename'), () => { openPlayer(file); setTimeout(() => $('#title')?.select(), 60); }],
		null,
		['folder', t('Show in folder'), () => ask('reveal', { name: file.name })],
		['out', t('Open in another program'), () => ask('play', { name: file.name })],
		null,
		['trash', t('Move to the Recycle Bin'), () => remove(file), { danger: true }],
	].filter(item => item === null || item));
}
function remove(file) {
	ask('delete', { names: [file.name] });
	if (playing?.name === file.name) closePlayer();
}
/** A line to type in, at the end of a menu. */
function menuInput(label, done) {
	return el('input', { placeholder: label, 'aria-label': label, maxLength: 60, spellcheck: false, onkeydown: e => {
		if (e.key !== 'Enter' || !e.target.value.trim()) return;
		closeMenu();
		done(e.target.value.trim());
	} });
}
function albumMenu(file, x, y) {
	openMenu(x, y, [
		...disk.albums.map(album => {
			const inside = album.files.includes(file.name);
			return ['check', album.name, () => { putInAlbum(file, album.name, !inside); albumMenu(file, x, y); }, { checked: inside, stay: true }];
		}),
		menuInput(t('New album'), name => putInAlbum(file, name, true)),
	], t('Albums'));
	if (!disk.albums.length) $('input', menu).focus();
}
function gameMenu(file, x, y) {
	const names = [...new Set(disk.files.map(f => f.game).filter(Boolean))].sort((a, b) => a.localeCompare(b)).slice(0, 12);
	openMenu(x, y, [
		...names.map(game => ['check', game, () => ask('game', { name: file.name, game }), { checked: game === file.game }]),
		menuInput(t('Another game'), game => ask('game', { name: file.name, game })),
	], t('Game'));
}
function sendAlbums(albums) {
	disk.albums = albums;
	ask('albums', { albums });
}
function putInAlbum(file, name, inside) {
	const albums = disk.albums.map(a => ({ ...a, files: a.files.filter(f => a.name !== name || f !== file.name) }));
	if (inside) {
		const album = albums.find(a => a.name.toLowerCase() === name.toLowerCase()) ?? albums[albums.push({ name, files: [] }) - 1];
		album.files.push(file.name);
		toast({ text: t('Added to {0}', album.name), good: true });
	}
	sendAlbums(albums);
}
const linkName = file => file.link ? t('Copy link ({0} h left)', Math.max(0, Math.floor((file.link_until - Date.now()) / 36e5))) : t('Create link');
function makeLink(file) {
	const go = () => {
		localStorage.linksKnown = 1;
		if (!file.link) toast({ text: t('Sending the clip'), good: true });
		const { title } = about(file);
		ask('link', { name: file.name, title, game: title.startsWith(file.game) ? '' : file.game });
	};
	// A link shows the file itself, so a voice that is only muted here would still be heard there.
	if (!file.link && playing?.name === file.name && $('#player').unsaved?.()) return toast({ text: t('The link would show the clip without your changes. Save a copy first.'), good: false });
	if (localStorage.linksKnown || file.link) return go();
	const box = el('dialog', { onclose: () => box.remove() },
		el('h2', {}, t('Create link')),
		el('p', {}, t('Klips sends a copy of this clip to the Klips server. Anyone with the link can watch it for 3 days.')),
		el('div', {}, el('button.act', { onclick: () => box.close() }, t('Cancel')), el('button.act.main', { onclick: () => { box.close(); go(); } }, icon('link'), t('Create link'))));
	document.body.append(box);
	box.showModal();
}

/* ---------- Library ---------- */

const NAMED = /^(.*?)( recording)? (\d{4}-\d\d-\d\d) (\d\d)-(\d\d)-\d\d\.\d{3}( edited.*)?\.\w+$/;
const known = new Set();
let firstList = true;

function about(file) {
	const parts = NAMED.exec(file.name);
	const made = parts ? new Date(`${parts[3]}T${parts[4]}:${parts[5]}`) : new Date(file.modified);
	return {
		title: parts ? (file.game || parts[1]) + (parts[6] ? `, ${t('edited')}` : '') : file.name.replace(/\.\w+$/, ''),
		time: made.toTimeString().slice(0, 5),
		made,
	};
}
function dayName(date) {
	const days = Math.round((new Date().setHours(12, 0, 0, 0) - new Date(date).setHours(12, 0, 0, 0)) / 864e5);
	if (days === 0) return t('Today');
	if (days === 1) return t('Yesterday');
	return date.toLocaleDateString(place(), { weekday: 'long', day: 'numeric', month: 'long', year: date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' });
}
function when({ made, time }) {
	const day = dayName(made);
	return `${day === t('Today') || day === t('Yesterday') ? day : made.toLocaleDateString(place(), { day: 'numeric', month: 'short', year: made.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' })}, ${time}`;
}
const weight = list => list.reduce((sum, f) => sum + f.size, 0);
const strip = file => file.frames ? `url("/strip/${encodeURIComponent(file.name)}?${file.modified}")` : 'none';

/** The first picture; moving the pointer across it leafs through the rest. */
function thumb(file) {
	const all = file.frames || 1, node = el('div.thumb', { '--strip': strip(file), '--all': all });
	node.onpointermove = e => {
		if (all < 2) return;
		const box = node.getBoundingClientRect(), at = Math.min(.999, Math.max(0, (e.clientX - box.left) / box.width));
		node.style.setProperty('--at', Math.floor(at * all));
		node.style.setProperty('--part', at);
	};
	node.onpointerleave = () => { node.style.removeProperty('--at'); node.style.removeProperty('--part'); };
	return node;
}
/** Several files at once: a click on a card picks it, and one button moves them all to the Recycle Bin. */
let picked = null; // names, or null when a click opens a clip
const chosen = () => listed().filter(f => picked.has(f.name));
function startPicking(on) {
	picked = on ? new Set() : null;
	showLibrary();
	(on ? $('.open', $('#library')) : $('#pick'))?.focus({ focusVisible: false });
}
function pickBar() {
	const list = chosen(), all = listed(), whole = list.length === all.length;
	$('#heading').replaceChildren(
		el('h1', {}, list.length ? t('Selected: {0}', list.length) : t('Click what you want to delete')),
		list.length ? el('span.facts', {}, size(weight(list))) : '');
	$('#picking').replaceChildren(
		el('button.act', { onclick: () => { picked = new Set(whole ? [] : all.map(f => f.name)); showLibrary(); $('#picking button').focus({ focusVisible: false }); } }, t(whole ? 'Select none' : 'Select all')),
		el('button.act', { onclick: () => startPicking(false) }, t('Cancel')),
		el('button.act.main', { disabled: !list.length, onclick: () => {
			const names = list.map(f => f.name);
			ask('delete', { names });
			disk.files = disk.files.filter(f => !names.includes(f.name));
			startPicking(false);
		} }, icon('trash'), t('Move to the Recycle Bin')));
}
function card(file, byDay) {
	const facts = about(file), ready = file.duration !== undefined;
	const isNew = !firstList && ready && !known.has(file.name);
	if (ready) known.add(file.name);
	const picture = thumb(file);
	if (ready && file.kind !== 'screenshot') picture.append(el('span.long', {}, file.kind === 'recording' && el('i'), clock(file.duration)));
	const own = !facts.title.startsWith(file.game) && file.game;
	const choose = () => {
		picked.delete(file.name) || picked.add(file.name);
		open.ariaPressed = String(picked.has(file.name));
		pickBar();
	};
	const open = el('button.open', { onclick: () => picked ? choose() : openPlayer(file, picture), 'aria-pressed': picked && String(picked.has(file.name)), 'aria-label': `${facts.title}, ${when(facts)}` }, picture,
		el('b', {}, facts.title), el('span.facts', {}, [own, byDay ? facts.time : when(facts), size(file.size)].filter(Boolean).join('  ·  ')));
	const more = el('button.more', { 'aria-label': t('More'), 'data-tip': t('More'), onclick: () => { const box = more.getBoundingClientRect(); clipMenu(file, box.left, box.bottom + 4); } }, icon('more'));
	if (picked) picture.append(el('span.tick', {}, icon('check')));
	const node = el(`div.card${ready ? '' : '.loading'}${isNew ? '.new' : ''}`, {}, open, !picked && more);
	node.oncontextmenu = e => {
		e.preventDefault();
		if (picked) return;
		const box = node.getBoundingClientRect(), keyboard = !e.clientX && !e.clientY;
		clipMenu(file, keyboard ? box.left + 20 : e.clientX, keyboard ? box.top + 20 : e.clientY);
	};
	return node;
}
/** A game or an album: up to three pictures of what is inside. */
function pile(name, list, onclick) {
	const newest = list.length ? when(about(list[0])) : '';
	return el('div.card', {}, el('button.open', { onclick, 'aria-label': `${name}, ${files(list.length)}` },
		el(`div.pile.n${Math.min(3, list.length)}`, {}, list.slice(0, 3).map(thumb)),
		el('b', {}, name), el('span.facts', {}, [files(list.length), list.length && size(weight(list)), newest].filter(Boolean).join('  ·  '))));
}
const empty = (picture, title, text, ...more) => el('div.empty', {}, picture, el('div', {}, el('h2', {}, title), el('p', {}, text), ...more));

const SORTS = { newest: 'Newest first', oldest: 'Oldest first', biggest: 'Biggest first', longest: 'Longest first', name: 'By name' };
const ORDER = {
	newest: (a, b) => about(b).made - about(a).made || b.modified - a.modified,
	oldest: (a, b) => about(a).made - about(b).made || a.modified - b.modified,
	biggest: (a, b) => b.size - a.size,
	longest: (a, b) => (b.duration || 0) - (a.duration || 0),
	name: (a, b) => about(a).title.localeCompare(about(b).title, place(), { numeric: true }),
};
const fits = text => text.toLowerCase().includes(words);
const inside = album => disk.files.filter(f => album.files.includes(f.name));
const order = () => SORTS[localStorage.sort] ? localStorage.sort : 'newest';
/** The files of the open game or album, or all of them. */
function within() {
	if (only?.album != null) return inside(disk.albums.find(a => a.name === only.album) ?? { files: [] });
	return only?.game != null ? disk.files.filter(f => f.game === only.game) : disk.files;
}
/** What the library shows now, in its order. */
const listed = () => within().filter(f => (kind === 'all' || f.kind === kind) && [f.name, f.game, ...f.people, ...f.tags.map(tag => `#${tag}`)].some(fits)).sort(ORDER[order()]);

function showLibrary() {
	if (!S) return;
	const main = $('#library'), top = main.scrollTop, clips = view === 'library';
	let list = within();
	const album = disk.albums.find(a => a.name === only?.album), sort = order();

	// The heading says what this is and how much of it there is.
	const heading = $('#heading'), typing = heading.contains(document.activeElement) && document.activeElement.matches('input');
	$('#picking').hidden = !picked;
	if (picked) pickBar();
	else if (!typing) {
		const name = !clips ? t(view === 'games' ? 'Games' : 'Albums') : album ? null : only?.game != null ? only.game || t('Other') : t('Library');
		const facts = clips ? `${files(list.length)}  ·  ${size(weight(list))}` : '';
		heading.replaceChildren(
			...(only ? [square('back', t('Back'), () => visit(only.album != null ? 'albums' : 'games'))] : []),
			name != null ? el('h1', {}, name) : el('input.title', { value: album.name, 'aria-label': t('Name of the album'), maxLength: 60, spellcheck: false, onkeydown: e => { if (e.key === 'Enter') e.target.blur(); }, onchange: e => renameAlbum(album, e.target.value.trim()) }),
			facts && el('span.facts', {}, list.length ? facts : ''),
			...(album ? [square('x', t('Remove the album, keep the clips'), () => { sendAlbums(disk.albums.filter(a => a !== album)); visit('albums'); toast({ text: t('Album removed, the clips stay'), good: true }); })] : []),
			...(view === 'albums' ? [el('button.act', { onclick: newAlbum }, icon('plus'), t('New album'))] : []));
	}
	$('#kinds').hidden = $('#sort').hidden = !clips || !!picked;
	$('.search').hidden = !!picked;
	$('#pick').hidden = !clips || !!picked || !list.length;
	$('#pick').ariaLabel = $('#pick').dataset.tip = t('Delete several files');
	$('#kinds').ariaLabel = t('Show');
	$('#kinds').replaceChildren(...[['all', 'All'], ['clip', 'Clips'], ['recording', 'Recordings'], ['screenshot', 'Screenshots']].map(([id, name]) =>
		el('button', { role: 'radio', 'aria-checked': String(kind === id), onclick: () => { kind = id; showLibrary(); } }, t(name))));
	$('#sort').ariaLabel = t('Order');
	$('#sort').replaceChildren(...Object.entries(SORTS).map(([id, name]) => el('option', { value: id }, t(name))));
	$('#sort').value = sort;
	$('#search').placeholder = $('#search').ariaLabel = t('Search');

	if (view === 'games') showGames(main);
	else if (view === 'albums') showAlbums(main);
	else {
		list = listed();
		const byDay = sort === 'newest' || sort === 'oldest', groups = new Map();
		for (const file of list) {
			const name = byDay ? dayName(about(file).made) : '';
			groups.set(name, [...groups.get(name) ?? [], file]);
		}
		main.replaceChildren(...list.length
			? [...groups].map(([name, files]) => el('section.group', {}, name && el('h2', {}, name, el('span', {}, size(weight(files)))), el('div.cards', {}, files.map(f => card(f, byDay)))))
			: [nothing(album)]);
		firstList = false;
	}
	main.scrollTop = top;
}
function nothing(album) {
	if (words || kind !== 'all') return empty(null, t('Nothing found'), t('No file fits this search.'));
	if (album) return empty(null, t('This album is empty'), t('Click a clip with the right button and pick "Add to album".'));
	const key = S.clips.find(c => c.key);
	return empty(keyPicture(key?.key.label), t('No clips yet'), key ? t('Play something and press {0}. The last {1} land here.', key.key.label, span(key.seconds)) : t('Set a clip key in Settings, then press it when something good happens.'));
}
/** The clip key and the strip of film it cuts. */
function keyPicture(label = '?') {
	const wide = Math.max(56, 24 + label.length * 9), frames = [0, 1, 2, 3].map(i => `<rect x="${wide + 46 + i * 44}" y="16" width="40" height="44" rx="2" class="${i > 1 ? 'hot' : 'cold'}"/>`).join('');
	return svg(`<rect x="2" y="10" width="${wide}" height="56" rx="8" class="key"/><rect x="8" y="12" width="${wide - 12}" height="44" rx="5" class="cap"/><text x="${2 + wide / 2}" y="35">${label}</text><path d="M${wide + 14} 38h18m-6-6 6 6-6 6" class="arrow"/>${frames}`, `0 0 ${wide + 224} 76`, 'drawing');
}
function showGames(main) {
	const games = new Map();
	for (const file of [...disk.files].sort(ORDER.newest)) games.set(file.game, [...games.get(file.game) ?? [], file]);
	const all = [...games].filter(([name]) => fits(name || t('Other')));
	main.replaceChildren(all.length
		? el('div.cards', {}, all.map(([game, list]) => pile(game || t('Other'), list, () => visit('library', { game }))))
		: words ? nothing() : empty(null, t('No games yet'), t('Clips are sorted by game on their own.')));
}
function showAlbums(main) {
	const all = disk.albums.filter(a => fits(a.name));
	main.replaceChildren(all.length
		? el('div.cards', {}, all.map(a => pile(a.name, inside(a).sort(ORDER.newest), () => visit('library', { album: a.name }))))
		: words ? nothing() : empty(null, t('No albums yet'), t('Albums keep your favourites together. One clip can be in many albums.')));
}
function newAlbum(e) {
	const box = e.currentTarget.getBoundingClientRect();
	openMenu(box.left, box.bottom + 6, [menuInput(t('Name of the album'), name => {
		if (disk.albums.some(a => a.name.toLowerCase() === name.toLowerCase())) return toast({ text: t('This album already exists'), good: false });
		sendAlbums([...disk.albums, { name, files: [] }]);
		visit('library', { album: name });
	})]);
	$('input', menu).focus();
}
function renameAlbum(album, name) {
	const taken = disk.albums.some(a => a !== album && a.name.toLowerCase() === name.toLowerCase());
	if (taken) toast({ text: t('This album already exists'), good: false });
	if (name && !taken) {
		only = { album: name };
		sendAlbums(disk.albums.map(a => a === album ? { ...a, name } : a));
	}
	setTimeout(showLibrary);
}

/* ---------- Player and editor ---------- */

/** Changes the page with a crossfade; a picture travels when both sides have it. */
function change(update, from) {
	if (!document.startViewTransition || document.hidden || still()) return update();
	if (from) from.style.viewTransitionName = 'film';
	document.startViewTransition(() => {
		if (from) from.style.viewTransitionName = '';
		update();
	});
}
function openPlayer(file, picture) {
	change(() => { playing = file; go('player'); }, picture);
}
function closePlayer() {
	change(() => { playing = null; go('library'); });
}

/** Writes people, tags or bookmarks of the open file. */
function label(change) {
	Object.assign(playing, change);
	const { name, people, tags, marks } = playing;
	ask('labels', { name, labels: { people, tags, marks } });
	$('#player').refresh();
}
/** Everything known about the open file, beside its picture. The lines to type in are never made again, so news from the program cannot empty them. */
function sidePanel() {
	const spot = (e, open) => { const box = e.currentTarget.getBoundingClientRect(); open(playing, box.left, box.bottom + 6); };
	const part = (name, ...more) => el('section', {}, el('h2', {}, t(name)), ...more);
	const chips = (list, text, open, drop) => list.map(word => el('span.word', {}, el('button', { onclick: () => open(word) }, text(word)), el('button', { 'aria-label': t('Remove {0}', word), onclick: () => drop(word) }, icon('x'))));
	const typed = (key, hint) => {
		const list = el('div.words'), known = el('datalist', { id: `known-${key}` });
		const input = el('input.text', { placeholder: t(hint), 'aria-label': t(hint), maxLength: 60, spellcheck: false });
		input.setAttribute('list', known.id);
		input.onfocus = () => known.replaceChildren(...[...new Set(disk.files.flatMap(f => f[key]))].filter(word => !playing[key].includes(word)).map(value => el('option', { value })));
		input.onkeydown = e => { if (e.key === 'Escape') { input.value = ''; input.blur(); } };
		input.onchange = () => {
			const word = input.value.trim().replace(/^#+/, '').trim();
			input.value = '';
			if (word && !playing[key].some(w => w.toLowerCase() === word.toLowerCase())) label({ [key]: [...playing[key], word] });
		};
		const text = word => key === 'tags' ? `#${word}` : word;
		return { nodes: [list, input, known], draw: () => list.replaceChildren(...chips(playing[key], text, word => visit('library', null, text(word)), word => label({ [key]: playing[key].filter(w => w !== word) }))) };
	};
	const people = typed('people', 'Add a person'), tags = typed('tags', 'Add a tag');
	const albums = el('div.words'), game = el('button.act', { onclick: () => visit('library', { game: playing.game }) }), facts = el('dl');
	const link = playing.kind !== 'screenshot' && el('button.act.main', { onclick: () => makeLink(playing) }, icon('link'), el('span'));
	const node = el('aside', { id: 'side', 'aria-label': t('Details') }, el('div.parts', {},
		part('People', ...people.nodes),
		part('Albums', albums, el('button.act', { onclick: e => spot(e, albumMenu) }, icon('plus'), t('Add to album'))),
		part('Tags', ...tags.nodes),
		part('Game', el('div.words', {}, game, square('pencil', t('Change game'), e => spot(e, gameMenu)))),
		part('Details', facts)),
	el('footer', {}, square('trash', t('Move to the Recycle Bin'), () => remove(playing)), link));
	return { node, draw() {
		people.draw();
		tags.draw();
		albums.replaceChildren(...chips(disk.albums.filter(a => a.files.includes(playing.name)).map(a => a.name), name => name, album => visit('library', { album }), album => putInAlbum(playing, album, false)));
		game.textContent = playing.game || t('Other');
		const { duration, height, width, codec, size: bytes } = playing;
		facts.replaceChildren(...[['Created', when(about(playing))], playing.kind !== 'screenshot' && duration && ['Length', clock(duration)], height && ['Picture', `${width}×${height}${CODECS[codec] ? `, ${CODECS[codec]}` : ''}`], ['Size', size(bytes)]]
			.filter(Boolean).flatMap(([name, value]) => [el('dt', {}, t(name)), el('dd', {}, value)]));
		if (link) $('span', link).textContent = linkName(playing);
	} };
}

const CODECS = { hevc: 'HEVC', h264: 'H.264' };
/** What is on the sound tracks after the first one, which has everything. Klips adds Discord whenever tracks are separate. */
const SOUNDS = { 3: ['Computer', 'Discord'], 4: ['Computer', 'Microphone', 'Discord'] };
const SPEEDS = [.25, .5, 1, 1.5, 2];
const RULER = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];
const SHAPES = { original: 0, tall: 9 / 16, square: 1 };

function showPlayer() {
	let file = playing;
	const main = $('#player'), shot = file.kind === 'screenshot';
	const name = el('input.title', { id: 'title', value: about(file).title, spellcheck: false, 'aria-label': t('Name') });
	name.onchange = () => { if (name.value.trim() !== about(file).title) ask('rename', { name: file.name, to: name.value }); };
	name.onkeydown = e => {
		e.stopPropagation();
		if (e.key === 'Escape') name.value = about(file).title;
		if (e.key === 'Enter' || e.key === 'Escape') name.blur();
	};
	// Nothing of the clip before this one may answer the keys.
	Object.assign(main, { toggle: null, cutHere: null, dropHere: null, skip: null, mark: null, mute: null, unsaved: null, voices: null });
	main.turn = by => {
		const all = listed(), next = all[all.findIndex(f => f.name === file.name) + by];
		if (next) openPlayer(next);
	};
	const turns = [['prev', 'Previous', 'Page Up', -1], ['next', 'Next', 'Page Down', 1]].map(([id, name, key, by]) => el(`button.turn.${id}`, { 'data-tip': t(name), 'data-key': key, 'aria-label': t(name), onclick: () => main.turn(by) }, icon(id)));
	const panel = sidePanel(), sided = () => localStorage.side ? localStorage.side === 'on' : innerWidth > 1040;
	const showSide = () => { main.classList.toggle('sided', sided()); toSide.ariaExpanded = String(sided()); };
	const toSide = square('side', t('Details'), () => { localStorage.side = sided() ? 'off' : 'on'; showSide(); });
	showSide();
	const facts = el('span.facts.twin');
	const more = square('more', t('More'), () => { const box = more.getBoundingClientRect(); clipMenu(file, box.right - 240, box.bottom + 6); });
	const header = el('header', {}, square('back', t('Back to the library'), closePlayer), name, facts,
		square('copy', t('Copy file'), () => ask('copy', { name: file.name })),
		!shot && square('link', t('Create link'), () => makeLink(file), { className: 'act square twin' }),
		square('albums', t('Add to album'), e => { const box = e.currentTarget.getBoundingClientRect(); albumMenu(file, box.left, box.bottom + 6); }, { className: 'act square twin' }), more, toSide);
	const url = () => `/file/${encodeURIComponent(file.name)}`;
	const tell = () => {
		facts.textContent = [!about(file).title.startsWith(file.game) && file.game, when(about(file)), file.height && `${file.width}×${file.height}`, CODECS[file.codec], size(file.size)].filter(Boolean).join('  ·  ');
		const all = listed(), at = all.findIndex(f => f.name === file.name);
		turns[0].hidden = at < 1;
		turns[1].hidden = at === all.length - 1;
		redraw(panel.node, panel.draw);
	};
	tell();
	main.refresh = () => { file = playing; tell(); };
	if (shot) {
		const picture = el('img', { src: url(), alt: about(file).title });
		main.renamed = () => { main.refresh(); name.value = about(file).title; picture.src = url(); };
		main.replaceChildren(header, el('div.halves', {}, el('div.work', {}, el('div.stage', {}, picture, turns)), panel.node));
		return;
	}

	const video = el('video', { src: url(), autoplay: true, preload: 'auto', muted: quiet });
	const crop = el('div', { id: 'crop' });
	const screen = el('div.screen', { '--ratio': (file.width || 16) / (file.height || 9) }, video, crop);
	const stage = el('div.stage', {}, screen, turns);
	video.onerror = () => stage.append(el('div.cannot', {}, el('p', {}, t(file.codec === 'hevc' ? 'Windows has no HEVC video extension, so this clip cannot play here. The file itself is fine.' : 'This file cannot play here.')), el('button.act', { onclick: () => ask('play', { name: file.name }) }, icon('out'), t('Open in another program'))));

	// What the copy will be: the pieces between the splits, some of them taken out.
	let length = file.duration || 0, from = 0, to = length, pieces = [{ a: 0, b: length, on: true }];
	let speed = 1, volume = 100, shape = 'original', side = .5;
	const sources = SOUNDS[file.sounds] ?? [], silent = new Set();
	let behind = false; // the picture waits for the sound
	let voices = []; // the tracks one by one, once something is muted
	const kept = () => {
		const out = [];
		for (const { a, b, on } of pieces) {
			const start = Math.max(a, from), end = Math.min(b, to);
			if (!on || end - start < .05) continue;
			if (out.length && out.at(-1)[1] === start) out.at(-1)[1] = end;
			else out.push([start, end]);
		}
		return out;
	};
	const cutLength = () => kept().reduce((sum, [a, b]) => sum + b - a, 0) / speed;
	const edited = () => from > 0 || to < length || pieces.some(p => !p.on) || speed !== 1 || volume !== 100 || shape !== 'original' || silent.size > 0;

	let film = el('canvas'), filled = 0, zoom = 1, held = false;
	const parts = el('div', { id: 'parts' }), before = el('div.cut'), after = el('div.cut'), keep = el('div', { id: 'keep' }), head = el('div', { id: 'head' });
	const grip = (id, label) => el('div.grip', { id, tabIndex: 0, role: 'slider', 'aria-label': label });
	const gripFrom = grip('from', t('Start')), gripTo = grip('to', t('End'));
	const bar = el('div', { id: 'trim' }, film, parts, before, after, keep, gripFrom, gripTo, head);
	const ruler = svg('', '0 0 1 1', 'ruler'), marks = el('div', { id: 'marks' });
	ruler.removeAttribute('viewBox');
	const line = el('div', { id: 'line' }, el('div', { id: 'rail' }, el('div.over', {}, ruler, marks), bar));
	line.style.viewTransitionName = 'film';
	const play = square('play', t('Play or pause'), () => toggle(), { 'data-key': 'Space' });
	const at = el('span.at'), result = el('span.facts');
	const split = el('button.act', { 'data-tip': t('Split at the white line'), 'data-key': 'S', onclick: () => cutHere() }, icon('split'), t('Split'));
	const drop = el('button.act', { 'data-tip': t('Take out the part under the white line'), 'data-key': 'Delete', onclick: () => dropHere() }, icon('trash'), el('span'));
	const reset = square('reset', t('Start over'), () => { from = 0; to = length; pieces = [{ a: 0, b: length, on: true }]; speed = 1; volume = 100; shape = 'original'; side = .5; silent.clear(); hear(); draw(); });
	const mark = el('button.act', { 'data-tip': t('Bookmark this moment, or remove its bookmark'), 'data-key': 'B', 'aria-pressed': 'false', onclick: () => main.mark() }, icon('mark'), t('Bookmark'));
	const sound = square('volume', t('Choose what to mute'), () => soundMenu());
	const hear = () => {
		video.muted = quiet || silent.size > 0;
		paint();
	};
	const soundMenu = () => {
		if (sources.length && !voices.length) ask('sounds', { name: file.name });
		const box = sound.getBoundingClientRect(), again = () => { hear(); draw(); soundMenu(); };
		openMenu(box.left, box.bottom + 6, [
			...sources.map(name => ['check', t(name), () => { silent.delete(name) || silent.add(name); again(); }, { checked: !silent.has(name), stay: true }]),
			sources.length ? null : el('p.reason', {}, t(S.separate_tracks ? 'All sound of this clip is on one track, so it cannot be split. New clips have separate tracks.' : 'All sound of this clip is on one track. Turn on separate tracks, and you can mute each part of new clips.')),
			...(sources.length || S.separate_tracks ? [] : [['check', t('Separate tracks'), () => { set({ separate_tracks: true }); soundMenu(); }, { checked: false, stay: true }]]),
			['quiet', t('Mute the player only'), () => { main.mute(); soundMenu(); }, { checked: quiet, stay: true }],
		], t('What you hear'));
	};
	const scale = el('input', { type: 'range', min: 0, max: 3, step: 1, value: 0, 'aria-label': t('Zoom of the timeline'), 'data-tip': t('Zoom of the timeline'), '--at': '0%', oninput: () => setZoom(2 ** scale.value) });
	const save = el('button.act.main', { onclick: () => { ask('edit', { name: file.name, edit: { parts: kept(), speed, volume, shape, place: side, silent: sources.flatMap((name, i) => silent.has(name) ? [i + 1] : []) } }); toast({ text: t('Making the copy'), good: true }); } }, icon('scissors'), t('Save copy'));
	const options = el('div.options');

	const here = () => pieces.find(p => video.currentTime < p.b - .001) ?? pieces.at(-1);
	const cutHere = () => {
		const now = video.currentTime, piece = here();
		if (now - piece.a < .1 || piece.b - now < .1) return;
		pieces.splice(pieces.indexOf(piece), 1, { ...piece, b: now }, { ...piece, a: now });
		draw();
	};
	const dropHere = () => {
		if (pieces.length < 2) return toast({ text: t('Split the clip first, then take out a part.'), good: false });
		const piece = here();
		piece.on = !piece.on;
		if (!kept().length) {
			piece.on = true;
			toast({ text: t('Something has to stay in the clip.'), good: false });
		}
		draw();
	};
	const part = s => length ? s / length * 100 : 0;
	const near = () => file.marks.find(m => Math.abs(m - video.currentTime) < .25);
	const drawMarks = () => marks.replaceChildren(...file.marks.filter(m => m <= length).map(m => {
		const name = `${t('Bookmark')} ${clock(m)}`;
		return el('button', { style: `left:${part(m)}%`, 'data-tip': name, 'aria-label': name, onpointerdown: e => e.stopPropagation(), onclick: () => move('head', m) }, icon('mark'));
	}));
	const drawRuler = () => {
		const wide = bar.clientWidth;
		if (!length || !wide) return;
		const step = RULER.find(s => s / length * wide >= 64) ?? RULER.at(-1), small = step / 5;
		let lines = '', names = '';
		for (let i = 0; i * small <= length; i++) {
			const x = (i * small / length * wide).toFixed(1), long = i % 5 === 0;
			lines += `M${x} ${long ? 16 : 20}V24`;
			if (long) names += `<text x="${x}" y="11">${clock(i * small)}</text>`;
		}
		ruler.innerHTML = `<path d="${lines}"/>${names}`;
	};
	/** The moment under the pointer, or under the white line, stays where it is. */
	function setZoom(to, x = null) {
		to = Math.min(8, Math.max(1, to));
		if (to === zoom) return;
		const pad = bar.offsetLeft, view = line.clientWidth;
		x ??= pad + part(video.currentTime) / 100 * bar.clientWidth - line.scrollLeft;
		if (x < 0 || x > view) x = view / 2;
		const under = (line.scrollLeft + x - pad) / bar.clientWidth;
		zoom = to;
		scale.value = Math.log2(zoom);
		scale.style.setProperty('--at', `${scale.value / 3 * 100}%`);
		line.firstChild.style.width = `${zoom * 100}%`;
		line.scrollLeft = under * bar.clientWidth + pad - x;
	}
	line.onwheel = e => {
		if (e.ctrlKey) setZoom(zoom * (e.deltaY < 0 ? 2 : .5), e.clientX - line.getBoundingClientRect().left);
		else if (zoom > 1) line.scrollLeft += e.deltaY || e.deltaX;
		else return;
		e.preventDefault();
	};
	let later;
	new ResizeObserver(() => {
		drawRuler();
		clearTimeout(later);
		later = setTimeout(() => {
			if (!bar.isConnected || !bar.clientWidth || bar.clientWidth === filled) return;
			filled = bar.clientWidth;
			// A new canvas stops the one that was still being filled.
			const old = film;
			old.replaceWith(film = el('canvas'));
			fillFilm(film, file, url());
			if (old.width) film.getContext('2d').drawImage(old, 0, 0, film.width, film.height);
		}, filled ? 200 : 0);
	}).observe(bar);
	function draw() {
		before.style.cssText = `left:0;width:${part(from)}%`;
		after.style.cssText = `left:${part(to)}%;width:${100 - part(to)}%`;
		gripFrom.style.left = `${part(from)}%`;
		gripTo.style.left = `${part(to)}%`;
		keep.style.cssText = `left:${part(from)}%;width:${part(to - from)}%`;
		for (const [node, value] of [[gripFrom, from], [gripTo, to]]) for (const [key, v] of [['min', 0], ['max', length], ['now', value.toFixed(1)]]) node.setAttribute(`aria-value${key}`, v);
		parts.replaceChildren(...pieces.map(p => el(`div${p.on ? '' : '.off'}`, { style: `left:${part(p.a)}%;width:${part(p.b - p.a)}%` })));
		video.playbackRate = speed;
		video.volume = Math.min(1, volume / 100);
		const ratio = SHAPES[shape], wide = ratio ? Math.min(1, ratio / ((file.width || 16) / (file.height || 9))) : 1;
		crop.hidden = wide === 1;
		crop.style.cssText = `width:${wide * 100}%;left:${(1 - wide) * side * 100}%`;
		redraw(options, () => options.replaceChildren(...[
			el('label', {}, t('Speed'), choice(t('Speed'), speed, SPEEDS.map(s => [s, `${s.toLocaleString(place())}×`]), v => { speed = v; draw(); })),
			el('label', {}, t('Sound'), ...level(t('Sound'), volume, 0, 200, v => `${v}%`, v => { volume = v; draw(); }, v => video.volume = Math.min(1, v / 100))),
			el('label', {}, t('Shape'), choice(t('Shape'), shape, [['original', t('Original')], ['tall', '9:16'], ['square', '1:1']], v => { shape = v; draw(); })),
			crop.hidden ? null : el('span.facts', {}, t('Drag the frame on the picture'))].filter(Boolean)));
		save.disabled = reset.disabled = !edited();
		result.textContent = edited() ? t('The copy will be {0} s', cutLength().toLocaleString(place(), { maximumFractionDigits: 1, minimumFractionDigits: 1 })) + (silent.size ? `, ${t('without: {0}', [...silent].map(name => t(name)).join(', '))}` : '') : t('Drag the ends, or split and take out a part');
	}
	let shown = '';
	const follow = () => {
		if (!main.contains(video)) return;
		const now = video.currentTime;
		head.style.left = `${part(now)}%`;
		if (zoom > 1 && !held && !video.paused) {
			const x = bar.offsetLeft + part(now) / 100 * bar.clientWidth;
			if (x < line.scrollLeft || x > line.scrollLeft + line.clientWidth) line.scrollLeft = x - 40;
		}
		let latest = 0;
		voices.forEach((voice, i) => {
			// They run all the time, only unheard, so a change is heard at once.
			voice.muted = quiet || !silent.size || silent.has(sources[i]);
			voice.volume = video.volume;
			const late = now - voice.currentTime;
			if (video.paused || video.seeking) {
				if (!voice.paused) voice.pause();
				if (!voice.seeking && Math.abs(late) > .005) voice.currentTime = now;
				return;
			}
			// Far away it jumps; a little late it runs a little faster, because a jump would be late again.
			if (!voice.seeking && Math.abs(late) > .25) voice.currentTime = now + .1 * speed;
			// The clocks jump by a few hundredths, so small steps are only believed when they last.
			voice.late = (voice.late ?? late) * .9 + late * .1;
			voice.playbackRate = speed * (Math.abs(voice.late) > .01 ? 1 + Math.max(-.05, Math.min(.05, voice.late)) : 1);
			if (voice.paused && !voice.ended) voice.play().catch(() => {});
			if (!voice.muted && !voice.ended) latest = Math.max(latest, late);
		});
		// Sound starts later than a picture. The picture crawls until what is heard has caught up.
		behind = latest > (behind ? .015 : .06);
		const pace = behind ? .0625 : speed;
		if (video.playbackRate !== pace) video.playbackRate = pace;
		const marked = String(near() !== undefined);
		if (mark.ariaPressed !== marked) mark.ariaPressed = marked;
		at.textContent = `${clock(now)} / ${clock(length)}`;
		const word = t(here().on ? 'Take out' : 'Put back');
		if (word !== shown) $('span', drop).textContent = shown = word;
		if (!video.paused && edited()) {
			// Plays what the copy will play.
			const list = kept();
			if (!list.some(([a, b]) => now >= a - .02 && now < b)) {
				const next = list.find(([a]) => a > now);
				if (next) video.currentTime = next[0];
				else { video.pause(); video.currentTime = list.at(-1)?.[1] ?? 0; }
			}
		}
		requestAnimationFrame(follow);
	};
	function toggle() {
		if (!video.paused) return video.pause();
		const list = kept();
		if (video.currentTime >= (list.at(-1)?.[1] ?? length) - .05) video.currentTime = list[0]?.[0] ?? 0;
		video.play().catch(() => {});
	}
	const paint = () => {
		play.replaceChildren(icon(video.paused ? 'play' : 'pause'));
		sound.replaceChildren(icon(quiet || silent.size && silent.size === sources.length ? 'quiet' : silent.size ? 'less' : 'volume'));
	};
	video.onplay = video.onpause = paint;
	video.onclick = toggle;
	video.onloadedmetadata = () => {
		if (Number.isFinite(video.duration)) {
			if (to === length) to = video.duration;
			pieces.at(-1).b = length = video.duration;
		}
		screen.style.setProperty('--ratio', video.videoWidth / video.videoHeight);
		draw();
		drawRuler();
		drawMarks();
	};
	const move = (which, value) => {
		if (which === 'from') video.currentTime = from = Math.min(Math.max(0, value), to - .5);
		else if (which === 'to') video.currentTime = to = Math.max(Math.min(length, value), from + .5);
		else return void (video.currentTime = Math.min(Math.max(0, value), length));
		draw();
	};
	const rail = line.firstChild;
	rail.onpointerdown = e => {
		if (!length || e.button) return;
		// Measured each time: the strip can be scrolled while it is held.
		const which = e.target.id, seconds = e => { const box = bar.getBoundingClientRect(); return (e.clientX - box.left) / box.width * length; };
		held = true;
		rail.setPointerCapture(e.pointerId);
		if (which === 'from' || which === 'to') video.pause();
		else move('head', seconds(e));
		rail.onpointermove = e => move(which, seconds(e));
		rail.onpointerup = rail.onpointercancel = () => { held = false; rail.onpointermove = null; };
	};
	bar.onkeydown = e => {
		const by = { ArrowLeft: -.1, ArrowRight: .1 }[e.key];
		if (!by || !e.target.classList.contains('grip')) return;
		e.stopPropagation();
		e.preventDefault();
		move(e.target.id, (e.target.id === 'from' ? from : to) + by);
	};
	crop.onpointerdown = e => {
		const box = screen.getBoundingClientRect(), start = e.clientX, was = side, room = box.width - crop.offsetWidth;
		let moved = false;
		crop.setPointerCapture(e.pointerId);
		crop.onpointermove = e => {
			moved ||= Math.abs(e.clientX - start) > 3;
			if (moved && room > 0) crop.style.left = `${(1 - crop.offsetWidth / box.width) * (side = Math.min(1, Math.max(0, was + (e.clientX - start) / room))) * 100}%`;
		};
		crop.onpointerup = () => { crop.onpointermove = crop.onpointerup = null; if (!moved) toggle(); };
	};
	Object.assign(main, {
		toggle, cutHere, dropHere,
		skip: by => move('head', video.currentTime + by),
		mark() {
			const old = near();
			label({ marks: old === undefined ? [...file.marks, +video.currentTime.toFixed(2)].sort((a, b) => a - b) : file.marks.filter(m => m !== old) });
		},
		mute() {
			quiet = !quiet;
			hear();
		},
		unsaved: edited,
		voices(name) {
			if (name !== file.name || voices.length) return;
			voices = sources.map((_, i) => el('audio', { src: `/sound/${i + 1}/${encodeURIComponent(name)}`, preload: 'auto' }));
			// Inside the page, so they fall silent together with the video when the clip is closed.
			stage.append(...voices);
		},
		refresh() {
			file = playing;
			tell();
			redraw(marks, drawMarks);
		},
		renamed() {
			const now = video.currentTime;
			main.refresh();
			name.value = about(file).title;
			if (decodeURIComponent(video.src).endsWith(`/${file.name}`)) return;
			video.src = url();
			video.currentTime = now;
		},
	});
	const skip = (id, name, key, by) => square(id, t(name), () => main.skip(by), { 'data-key': key });
	main.replaceChildren(header, el('div.halves', {}, el('div.work', {}, stage,
		el('div.controls', {}, el('div', {}, mark, split, drop, reset),
			el('div', {}, skip('back5', 'Back 5 seconds', '←', -5), play, skip('next5', 'Forward 5 seconds', '→', 5), at),
			el('div', {}, sound, square('minus', t('Zoom out'), () => setZoom(zoom / 2)), scale, square('plus', t('Zoom in'), () => setZoom(zoom * 2)))),
		line,
		el('div.controls', {}, options, el('div.end', {}, result, save))), panel.node));
	paint();
	draw();
	follow();
}

/** Fills the strip with pictures from the clip, each in its true shape. */
async function fillFilm(canvas, file, url) {
	// No browser draws on a canvas wider than this.
	const box = canvas.getBoundingClientRect(), scale = Math.min(devicePixelRatio, 16384 / box.width), high = canvas.height = Math.round(box.height * scale), wide = canvas.width = Math.round(box.width * scale);
	const tile = Math.round(high * (file.width || 16) / (file.height || 9)), many = Math.ceil(wide / tile), pen = canvas.getContext('2d');
	// The few pictures the library has are there at once.
	if (file.frames) {
		const strip = new Image();
		strip.src = `/strip/${encodeURIComponent(file.name)}?${file.modified}`;
		await strip.decode().catch(() => {});
		const one = strip.naturalWidth / file.frames;
		if (one) for (let i = 0; i < many; i++) pen.drawImage(strip, Math.floor(i / many * file.frames) * one, 0, one, strip.naturalHeight, i * tile, 0, tile, high);
	}
	const video = el('video', { src: url, muted: true, preload: 'auto' });
	const heard = name => new Promise(done => { video.addEventListener(name, done, { once: true }); video.addEventListener('error', done, { once: true }); });
	await heard('loadeddata');
	for (let i = 0; i < many && canvas.isConnected && !video.error; i++) {
		const ready = heard('seeked');
		video.currentTime = Math.min((i + .5) * tile / wide, .999) * video.duration;
		await ready;
		pen.drawImage(video, i * tile, 0, tile, high);
	}
	video.removeAttribute('src');
	video.load();
}

/* ---------- Settings ---------- */

let sent = '';
function set(change) {
	S = { ...S, ...change };
	sent = JSON.stringify(S);
	ask('set', { settings: S });
	dress();
	buildBar();
}
/** For anything that is not dragged: change and draw the page again. */
function pick(change) {
	set(change);
	showSettings();
}
/** Draws a part again and leaves the keyboard where it was. */
function redraw(main, update) {
	const label = main.contains(document.activeElement) && document.activeElement.getAttribute('aria-label');
	update();
	if (label) main.querySelector(`[aria-label="${CSS.escape(label)}"]`)?.focus({ preventScroll: true });
}

const row = (name, note, control, more = '') => el(`div.row${more}`, {}, el('div', {}, el('b', {}, name), note && el('small', {}, note)), el('div', {}, control));
const toggle = (key, name, note, more) => row(name, note, el('input.switch', { type: 'checkbox', role: 'switch', checked: S[key], 'aria-label': name, onchange: e => pick({ [key]: e.target.checked }) }), more);
/** A slider with its value; the change counts when the hand lets go. */
function level(name, value, min, max, text, changed, live) {
	const out = el('output', {}, text(value));
	const input = el('input', { type: 'range', min, max, value, 'aria-label': name });
	const paint = () => input.style.setProperty('--at', `${(input.value - min) / (max - min) * 100}%`);
	input.oninput = () => { paint(); out.textContent = text(Number(input.value)); live?.(Number(input.value)); };
	input.onchange = () => changed(Number(input.value));
	paint();
	return [input, out];
}
const choice = (name, value, options, changed) => el('div.choice', { role: 'radiogroup', 'aria-label': name }, options.map(([id, text, why]) =>
	el('button', { role: 'radio', 'aria-checked': String(id === value), 'aria-label': `${name}: ${text}`, disabled: !!why, title: why || '', onclick: () => changed(id) }, text)));
/** Big choices with a drawing. */
const tiles = (name, value, options, changed) => el('div.tiles', { role: 'radiogroup', 'aria-label': name }, options.map(([id, text, note, picture, why]) =>
	el('button', { role: 'radio', 'aria-checked': String(id === value), 'aria-label': text, disabled: !!why, onclick: e => changed(id, e) }, picture, el('b', {}, text), note && el('small', {}, note))));
const list = (name, value, options, changed) => {
	const select = el('select', { 'aria-label': name, onchange: () => changed(select.value) }, options.map(([id, text]) => el('option', { value: id }, text)));
	select.value = value;
	return select;
};
const chips = (names, remove) => el('div.chips', {}, names.map(name => el('span', {}, name, el('button', { 'aria-label': t('Remove {0}', name), onclick: () => remove(name) }, icon('x')))));

const KEY_NAMES = { Space: 'Space', PageUp: 'Page Up', PageDown: 'Page Down', PrintScreen: 'Print Screen', ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Backquote: '`', Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']', Backslash: '\\', Semicolon: ';', Quote: "'", Comma: ',', Period: '.', Slash: '/' };
/** A button that waits for a key. Global keys may not steal plain letters from typing. */
function keyButton(name, key, changed, global = true) {
	const button = el('button.key', { 'aria-label': `${name}: ${key?.label ?? t('Not set')}` }, key?.label ?? t('Not set'));
	button.onclick = () => {
		if (button.classList.contains('listening')) return;
		button.classList.add('listening');
		button.textContent = t('Press a key');
		ask('hold_keys', { on: true });
		const stop = value => {
			removeEventListener('keydown', down, true);
			removeEventListener('keyup', up, true);
			removeEventListener('mousedown', click, true);
			button.classList.remove('listening');
			button.textContent = key?.label ?? t('Not set');
			if (value !== undefined) changed(value);
			ask('hold_keys', { on: false });
		};
		const save = (e, vk, label) => {
			const mods = global ? [[e.ctrlKey, 2, 'Ctrl'], [e.altKey, 1, 'Alt'], [e.shiftKey, 4, 'Shift'], [e.metaKey, 8, 'Win']].filter(m => m[0]) : [];
			stop({ mods: mods.reduce((sum, m) => sum + m[1], 0), vk, label: [...mods.map(m => m[2]), label].join(' + ') });
		};
		// The middle button and the ones on the side; left and right stay for clicking.
		const click = e => {
			const at = [1, 3, 4].indexOf(e.button);
			if (at < 0) return stop();
			e.preventDefault();
			e.stopImmediatePropagation();
			save(e, 4 + at, t('Mouse {0}', 3 + at));
		};
		const take = e => {
			const types = /^(Key|Digit|Space|Enter|Tab|Backquote|Minus|Equal|Bracket|Backslash|Semicolon|Quote|Comma|Period|Slash|Arrow)/.test(e.code);
			if (global && types && !e.altKey && !e.ctrlKey && !e.metaKey) return toast({ text: t('Hold Ctrl or Alt with this key, otherwise it stops working in every other program.'), good: false });
			const label = KEY_NAMES[e.code] ?? e.code.replace(/^Key|^Digit/, '').replace(/^Numpad/, 'Num ');
			save(e, e.keyCode, label);
		};
		const down = e => {
			e.preventDefault();
			e.stopImmediatePropagation();
			if (e.key === 'Escape') return stop();
			if (e.key === 'Backspace' || e.key === 'Delete') return stop(null);
			if (global && ['Control', 'Alt', 'Shift', 'Meta', 'AltGraph'].includes(e.key)) return;
			take(e);
		};
		// Windows only tells about Print Screen when it is let go.
		const up = e => { if (e.code === 'PrintScreen') take(e); };
		addEventListener('keydown', down, true);
		addEventListener('keyup', up, true);
		addEventListener('mousedown', click, true);
	};
	return button;
}
const takenNote = key => key && around.taken.includes(key.label) && el('small.warn', {}, t('{0} is used by another program. Pick another key.', key.label));

/* Drawings for the settings. */
const screenPicture = inside => svg(`<rect class="glass" x="2" y="2" width="116" height="66" rx="5"/>${inside}`, '0 0 120 70', 'drawing');
const windows = game => `<rect class="${game ? 'cold' : 'hot'}" x="10" y="12" width="38" height="30" rx="2"/><rect class="hot" x="40" y="20" width="66" height="38" rx="2"/><path class="mark" d="m67 31 14 8-14 8z"/>`;
/** The same ball, drawn with more and more dots. */
function ball(n) {
	let dots = '';
	const each = 64 / n;
	for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) {
		const dx = (x + .5) / n * 2 - 1, dy = (y + .5) / n * 2 - 1, r = Math.hypot(dx, dy);
		if (r < 1) dots += `<rect x="${(x * each).toFixed(2)}" y="${(y * each).toFixed(2)}" width="${(each + .06).toFixed(2)}" height="${(each + .06).toFixed(2)}" opacity="${(1 - .72 * Math.min(1, Math.hypot(dx + .35, dy + .4) / 1.5)).toFixed(2)}"/>`;
	}
	return svg(`<g class="ball">${dots}</g>`, '0 0 64 64', 'drawing');
}
const PRESETS = { low: [360, 30, 3, 3], standard: [720, 60, 10, 7], high: [1080, 60, 20, 15] };
const LENGTHS = [15, 30, 45, 60, 90, 120, 180, 300];
const THEMES = [
	['gold', 'Glowing gold', ['#3b2416', '#f6e7bd', '#ffc52e']],
	['bottle', 'Bottle green', ['#0e3426', '#efe6d3', '#ff5232']],
	['petrol', 'Petrol lime', ['#083a48', '#f1fafd', '#c9f52c']],
	['pool', 'Pool arcade', ['#5cc9e8', '#17123d', '#ff7fc0']],
	['cherry', 'Cherry ice', ['#430f1e', '#fff0ea', '#8fe0ff']],
];

/** What clips weigh with these settings, and what they weighed so far. */
function weights() {
	const per = seconds => S.bitrate * 1e6 / 8 * seconds;
	const tall = S.height || around.monitors[S.monitor]?.[1];
	const made = disk.files.filter(f => f.duration > 3 && f.kind !== 'screenshot' && f.codec === S.codec && f.height === tall).slice(0, 12);
	const usual = made.length > 2 ? weight(made) / made.reduce((sum, f) => sum + f.duration, 0) : 0;
	const rows = [...new Set(S.clips.map(c => c.seconds))].sort((a, b) => a - b).map(s => [t('{0} clip', span(s)), per(s), usual * s]);
	const most = Math.max(...rows.map(r => r[1]));
	return el('div.weigh', {},
		...rows.map(([name, bytes, real]) => el('div', {}, el('b', {}, name), el('i', { '--part': bytes / most, '--real': real && real < bytes ? real / bytes : 0 }), el('small', {}, real && real < bytes ? t('usually {0}', size(real)) : ''), el('strong', {}, t('up to {0}', size(bytes))))),
		el('p', {}, t('An hour of recording takes up to {0}. While it waits for the key, Klips keeps up to {1} in temporary files.', size(per(3600)), size(per(Math.max(...S.clips.map(c => c.seconds)))))));
}

function sections() {
	const hevc = S.codec === 'hevc';
	const preset = Object.keys(PRESETS).find(name => {
		const [height, fps, h264, h265] = PRESETS[name];
		return S.height === height && S.fps === fps && S.bitrate === (hevc ? h265 : h264);
	});
	const monitor = around.monitors[S.monitor] ?? [1920, 1080];
	const card = around.encoders?.[S.codec];
	const clip = i => change => pick({ clips: S.clips.map((c, j) => j === i ? { ...c, ...change } : c) });
	const lengths = now => [...new Set([...LENGTHS, now])].sort((a, b) => a - b).map(s => [s, span(s)]);
	const programs = Object.entries(around.programs ?? {}).filter(([exe]) => !S.more_games.includes(exe));
	const nameOf = exe => around.programs?.[exe] ?? exe.replace(/\.exe$/i, '');
	const without = (key, exe) => pick({ [key]: S[key].filter(x => x !== exe) });

	return [
		['clips', 'scissors', t('Clips'), [
			toggle('clipping', t('Capture clips'), t('Keeps the last moments ready, so you can save them after they happen.')),
			tiles(t('What to record'), S.capture, [
				['game', t('The game'), t('Only its window. Without a game Klips waits.'), screenPicture(windows(true))],
				['screen', t('The whole screen'), t('Everything you see, all the time.'), screenPicture(windows(false) + '<rect class="edge" x="2" y="2" width="116" height="66" rx="5"/>')],
			], capture => pick({ capture })),
			S.capture === 'game' && row(t('Missing a game?'), t('Klips finds most games on its own. Start the program and add it here.'),
				list(t('Add a program'), '', [['', t('Add a program')], ...programs], exe => exe && pick({ more_games: [...S.more_games, exe], not_games: S.not_games.filter(x => x !== exe) }))),
			S.capture === 'game' && S.more_games.length > 0 && row(t('Your games'), '', chips(S.more_games.map(nameOf), name => without('more_games', S.more_games.find(exe => nameOf(exe) === name))), '.sub'),
			S.capture === 'game' && state.game && row(t('Now playing: {0}', state.game), t('Not a game? Klips will leave it alone.'), el('button.act', { onclick: () => ask('not_a_game') }, t('Not a game')), '.sub'),
			S.capture === 'game' && S.not_games.length > 0 && row(t('Left alone'), '', chips(S.not_games.map(nameOf), name => without('not_games', S.not_games.find(exe => nameOf(exe) === name))), '.sub'),
			...S.clips.map((c, i) => el('div.row', {},
				el('div', {}, el('b', {}, t(i ? 'Another clip key' : 'Clip key')), takenNote(c.key) || (!i && el('small', {}, t('Each key can save a different length. Mouse buttons work too.')))),
				el('div', {}, list(`${t('Clip length')} ${i + 1}`, c.seconds, lengths(c.seconds), v => clip(i)({ seconds: Number(v) })), keyButton(`${t('Clip key')} ${i + 1}`, c.key, key => clip(i)({ key })),
					S.clips.length > 1 && el('button.plain', { 'data-tip': t('Remove'), 'aria-label': `${t('Remove')} ${i + 1}`, onclick: () => pick({ clips: S.clips.filter((_, j) => j !== i) }) }, icon('x'))))),
			S.clips.length < 5 && el('div.row', {}, el('div'), el('div', {}, el('button.act', { onclick: () => pick({ clips: [...S.clips, { key: null, seconds: 60 }] }) }, icon('plus'), t('Add a clip key')))),
			row(t('Record key'), t('Starts a long recording, then stops it.'), [takenNote(S.record_key), keyButton(t('Record key'), S.record_key, key => pick({ record_key: key }))]),
			row(t('Screenshot key'), '', [takenNote(S.screenshot_key), keyButton(t('Screenshot key'), S.screenshot_key, key => pick({ screenshot_key: key }))]),
		]],
		['quality', 'monitor', t('Quality'), [
			tiles(t('Preset'), preset, [['low', t('Low'), 8], ['standard', t('Standard'), 16], ['high', t('High'), 32]].map(([id, name, dots]) => {
				const [height, fps, h264, h265] = PRESETS[id], bytes = (hevc ? h265 : h264) * 1e6 / 8 * (S.clips[0]?.seconds ?? 30);
				return [id, name, `${height}p, ${fps} FPS, ${t('{0} a clip', size(bytes))}`, ball(dots)];
			}), id => {
				const [height, fps, h264, h265] = PRESETS[id];
				pick({ height, fps, bitrate: hevc ? h265 : h264 });
			}),
			weights(),
			row(t('Resolution'), '', list(t('Resolution'), S.height, [[0, t('Same as the game or the screen')], ...[2160, 1440, 1080, 720, 480, 360].filter(h => h <= monitor[1] || h === S.height).map(h => [h, `${h}p`])], v => pick({ height: Number(v) }))),
			row(t('Frames per second'), t('More than the game runs at gives nothing.'), choice(t('Frames per second'), S.fps, [24, 30, 60, 120, 144].map(f => [f, String(f)]), fps => pick({ fps }))),
			row(t('Bitrate'), t('Higher looks better in fast scenes and makes bigger files.'), level(t('Bitrate'), S.bitrate, 1, 100, v => `${v} Mbps`, bitrate => pick({ bitrate }))),
			row(t('Codec'), t('HEVC (H.265) looks the same in a smaller file. H.264 plays everywhere.'), choice(t('Codec'), S.codec, [['h264', 'H.264'], ['hevc', 'HEVC']], codec => pick({ codec, bitrate: preset ? PRESETS[preset][codec === 'hevc' ? 3 : 2] : S.bitrate }))),
			row(t('Encoder'), t(!around.encoders ? 'Looking at your graphics card.' : card ? 'The graphics card is easier on your games.' : 'Your graphics card cannot make this codec, so the processor does it.'), choice(t('Encoder'), card || !around.encoders ? S.encoder : 'cpu', [['gpu', t('Graphics card'), around.encoders && !card ? t('Not available for this codec') : ''], ['cpu', t('Processor')]], encoder => pick({ encoder }))),
			around.monitors.length > 1 && row(t('Monitor'), t('Used for the whole screen and for screenshots.'), choice(t('Monitor'), S.monitor, around.monitors.map(([w, h], i) => [i, `${i + 1}: ${w}×${h}`]), monitor => pick({ monitor }))),
			toggle('cursor', t('Show the mouse pointer')),
		]],
		['sound', 'volume', t('Sound'), [
			row(t('Computer sound'), S.pc_sound === 'apps' ? t('Only the programs you pick below.') : '', choice(t('Computer sound'), S.pc_sound, [['all', t('Everything')], ['apps', t('Chosen programs')], ['off', t('Off')]], pc_sound => pick({ pc_sound }))),
			S.pc_sound !== 'off' && row(t('Volume'), '', level(t('Computer volume'), S.pc_volume, 0, 200, v => `${v}%`, pc_volume => set({ pc_volume }))),
			...(S.pc_sound === 'apps' ? soundPrograms() : []),
			toggle('mic', t('Microphone')),
			...(S.mic ? [
				row(t('Device'), '', list(t('Microphone device'), S.mic_device, [['', t('Windows default')], ...(around.mics ?? []).map(m => [m.id, m.name]), ...(S.mic_device && !around.mics?.some(m => m.id === S.mic_device) ? [[S.mic_device, t('Not connected')]] : [])], mic_device => pick({ mic_device })), '.sub'),
				row(t('Volume'), '', level(t('Microphone volume'), S.mic_volume, 0, 200, v => `${v}%`, mic_volume => set({ mic_volume })), '.sub'),
				row(t('Test'), state.live ? t('Say something. The bar moves when Klips hears you.') : t('Works while Klips is recording.'), el('div.meter', {}, el('i')), '.sub'),
				toggle('mic_denoise', t('Reduce noise'), t('Quiets fans and hum.'), '.sub'),
				toggle('mic_mono', t('Same sound in both ears'), t('For microphones that are heard on one side.'), '.sub'),
				row(t('Push to talk'), t(S.talk_key ? 'The microphone is only recorded while you hold this key.' : 'Set a key to record the microphone only while you hold it.'), [S.talk_key && el('button.plain', { 'data-tip': t('Remove'), 'aria-label': t('Remove push to talk'), onclick: () => pick({ talk_key: null }) }, icon('x')), keyButton(t('Push to talk'), S.talk_key, key => pick({ talk_key: key }), false)], '.sub'),
			] : []),
			toggle('separate_tracks', t('Separate tracks'), t(S.mic ? 'For editing: 1 everything, 2 computer, 3 microphone, 4 Discord.' : 'For editing: 1 everything, 2 computer, 3 Discord.')),
		]],
		['storage', 'drive', t('Storage'), [
			el('div.row', {}, el('div', {}, el('b', {}, t('Folder')), el('small.path', {}, S.folder)), el('div', {}, el('button.act', { onclick: () => ask('open_folder') }, t('Open')), el('button.act', { onclick: () => ask('pick_folder') }, t('Change')))),
			drivePicture(),
			row(t('Limit'), S.limit_gb ? t('Over the limit, the oldest files go to the Recycle Bin. Files you renamed or put in an album stay.') : '', list(t('Storage limit'), S.limit_gb, [[0, t('No limit')], ...[1, 5, 10, 25, 50, 100, 200, 500].map(g => [g, `${g} GB`])], v => pick({ limit_gb: Number(v) }))),
			S.limit_gb > 0 && toggle('limit_recordings_only', t('Only remove long recordings'), t('Clips and screenshots always stay.'), '.sub'),
			row(t('Your name'), t('Shown next to clips you share. Empty means no name.'), el('input.text', { value: S.link_name, maxLength: 32, 'aria-label': t('Your name'), spellcheck: false, onchange: e => pick({ link_name: e.target.value }) })),
		]],
		['notes', 'bell', t('Notes in the game'), [
			toggle('popup', t('Show notes over the game'), t('When a game starts being recorded and when a clip is saved. They never appear in clips.')),
			S.popup && row(t('Corner'), t('Click where notes should appear.'), cornerPicker(), '.sub'),
			S.popup && row(t('How long'), '', choice(t('How long'), S.popup_seconds, [2, 4, 7, 12].map(s => [s, `${s} s`]), popup_seconds => pick({ popup_seconds })), '.sub'),
			toggle('save_sound', t('Sound when a clip is saved'), t('So you know it worked without leaving the game.')),
			S.save_sound && row(S.sound_name || t('The Klips sound'), t('Pick any sound or video. Klips plays its first 10 seconds.'), [
				S.sound_name && square('x', t('Back to the Klips sound'), () => pick({ sound_name: '' })),
				el('button.act', { onclick: () => ask('try_sound') }, t('Listen')),
				el('button.act', { onclick: () => ask('pick_sound') }, t('Change')),
			], '.sub'),
		]],
		['look', 'look', t('Look'), [
			tiles(t('Colors'), S.theme, THEMES.map(([id, name, colors]) => [id, t(name), '', el('span.swatch', {}, colors.map(c => { const i = el('i'); i.style.background = c; return i; }))]), iris),
			row(t('Language'), '', choice(t('Language'), S.language, [['en', 'English'], ['pl', 'Polski']], language => pick({ language }))),
		]],
		['ease', 'person', t('Accessibility'), [
			row(t('Text size'), '', el('div.choice.sizes', { role: 'radiogroup', 'aria-label': t('Text size') }, [90, 100, 115, 130].map(s => { const b = el('button', { role: 'radio', 'aria-checked': String(S.text_size === s), 'aria-label': `${t('Text size')}: ${s}%`, 'data-tip': `${s}%`, onclick: () => pick({ text_size: s }) }, 'Aa'); b.style.fontSize = `${s * .14}px`; return b; }))),
			toggle('contrast', t('Higher contrast'), t('Stronger lines and brighter small text.')),
			toggle('calm', t('Less motion'), t('Things appear at once instead of moving.')),
			toggle('names', t('Names next to the icons'), t('The bar on top always says what each icon does.')),
		]],
		['klips', 'power', t('Start'), [
			toggle('autostart', t('Start with Windows'), t('Klips waits in the tray, next to the clock.')),
			row(t('Version {0}', around.version), t('Klips looks for a new version every time it starts, and updates itself.')),
		]],
	];
}
function drivePicture() {
	const mine = weight(disk.files), other = Math.max(0, disk.total - disk.free - mine);
	const part = n => disk.total ? n / disk.total * 100 : 0;
	return el('div.drive', {},
		el('div', {}, el('i.mine', { style: `width:max(3px,${part(mine)}%)` }), el('i.other', { style: `width:${part(other)}%` })),
		el('p', {}, el('span', {}, el('i.mine'), t('Klips: {0}', size(mine))), el('span', {}, el('i.other'), t('Everything else: {0}', size(other))), el('span', {}, el('i'), t('Free: {0}', size(disk.free)))));
}
function cornerPicker() {
	const names = { 'top-left': 'Top left', 'top-right': 'Top right', 'bottom-left': 'Bottom left', 'bottom-right': 'Bottom right' };
	return el('div.corners', { role: 'radiogroup', 'aria-label': t('Corner') }, Object.entries(names).map(([id, name]) =>
		el(`button.${id}`, { role: 'radio', 'aria-checked': String(S.popup_corner === id), 'aria-label': t(name), 'data-tip': t(name), onclick: () => { pick({ popup_corner: id }); ask('try_note'); } }, el('i'))));
}
function soundPrograms() {
	const apps = around.apps ?? [];
	const all = [...S.apps.map(a => ({ id: a.exe, name: apps.find(x => x.id === a.exe)?.name ?? a.exe.replace(/\.exe$/i, '') })), ...apps.filter(a => !S.apps.some(x => x.exe === a.id))];
	if (!all.length) return [row(t('Programs'), t(around.apps ? 'Nothing plays sound right now. Start the game and come back here.' : 'Looking for programs.'), '', '.sub')];
	return all.map(({ id, name }) => {
		const mine = S.apps.find(a => a.exe === id);
		return row(name, '', [...(mine ? level(`${t('Volume')}: ${name}`, mine.volume, 0, 200, v => `${v}%`, volume => set({ apps: S.apps.map(a => a.exe === id ? { ...a, volume } : a) })) : []),
			el('input.switch', { type: 'checkbox', role: 'switch', checked: !!mine, 'aria-label': t('Record {0}', name), onchange: e => pick({ apps: e.target.checked ? [...S.apps, { exe: id, volume: 100 }] : S.apps.filter(a => a.exe !== id) }) })], '.sub');
	});
}
/** New colors open like an iris from the swatch. */
function iris(theme, e) {
	if (theme === S.theme) return;
	if (!document.startViewTransition || still()) return pick({ theme });
	const box = e.currentTarget.getBoundingClientRect();
	root.style.setProperty('--x', `${e.clientX || box.left + box.width / 2}px`);
	root.style.setProperty('--y', `${e.clientY || box.top + box.height / 2}px`);
	root.classList.add('iris');
	document.startViewTransition(() => pick({ theme })).finished.finally(() => root.classList.remove('iris'));
}

let wanted = ''; // what is typed in the search of the settings
function showSettings() {
	const main = $('#settings'), top = main.scrollTop;
	redraw(main, () => {
		const all = sections();
		const find = el('input', { type: 'search', placeholder: t('Find a setting'), 'aria-label': t('Find a setting'), value: wanted, spellcheck: false, oninput: e => { wanted = e.target.value; sift(); } });
		main.replaceChildren(
			el('div', { id: 'jump' }, el('label.search', {}, icon('search'), find),
				...all.map(([id, picture, name]) => el('button', { 'data-to': id, onclick: () => $(`#s-${id}`).scrollIntoView({ behavior: still() ? 'auto' : 'smooth' }) }, icon(picture), name))),
			el('div', { id: 'pages' }, all.map(([id, , name, rows]) => el('section', { id: `s-${id}` }, el('h2', {}, name), rows)), el('p', { id: 'none', hidden: true }, t('No setting like that.'))));
		main.scrollTop = top;
	});
	sift();
	showBar();
}
/** Leaves only the settings that match the search. */
function sift() {
	const text = wanted.trim().toLowerCase();
	let any = false;
	for (const section of $('#pages').querySelectorAll('section')) {
		const title = $('h2', section).textContent.toLowerCase().includes(text);
		let some = false;
		for (const part of section.children) {
			if (part.matches('h2')) continue;
			part.hidden = !title && !`${part.textContent} ${part.ariaLabel ?? ''}`.toLowerCase().includes(text);
			some ||= !part.hidden;
		}
		section.hidden = !some;
		any ||= some;
	}
	$('#none').hidden = any;
	spot();
}
/** Marks the part of the settings that is on screen. */
function spot() {
	const main = $('#settings'), top = main.getBoundingClientRect().top;
	const parts = [...main.querySelectorAll('section:not([hidden])')];
	const end = main.scrollTop > 0 && main.scrollTop + main.clientHeight >= main.scrollHeight - 2;
	const here = end ? parts.at(-1) : parts.findLast(s => s.getBoundingClientRect().top - top < 90) ?? parts[0];
	for (const button of main.querySelectorAll('#jump button')) button.classList.toggle('here', here?.id === `s-${button.dataset.to}`);
}
$('#settings').onscroll = spot;

/* ---------- Page ---------- */

function go(next) {
	view = next;
	picked = null;
	const shelf = next === 'library' || next === 'games' || next === 'albums';
	$('#library').hidden = $('#tools').hidden = !shelf;
	$('#player').hidden = next !== 'player';
	$('#settings').hidden = next !== 'settings';
	$('#player').replaceChildren(); // stops the video
	showPlace();
	if (shelf) showLibrary();
	if (next === 'player') showPlayer();
	if (next === 'settings') { ask('devices'); showSettings(); }
}
function visit(next, narrowed = null, search = '') {
	if (view === next && !narrowed && !only) return;
	change(() => {
		playing = null;
		only = narrowed;
		words = ($('#search').value = search).toLowerCase();
		if (search) kind = 'all';
		document.activeElement?.blur();
		$('#library').scrollTop = 0;
		go(next);
	});
}
$('#search').oninput = e => { words = e.target.value.trim().toLowerCase(); showLibrary(); };
$('#pick').onclick = () => startPicking(true);
$('#sort').onchange = e => { localStorage.sort = e.target.value; showLibrary(); };
addEventListener('keydown', e => {
	if (e.key === 'f' && e.ctrlKey) {
		e.preventDefault();
		return (view === 'settings' ? $('#jump input') : $('#search'))?.focus();
	}
	if (e.target.closest?.('input, select, dialog, #menu')) return;
	const player = $('#player');
	if (e.key === 'Escape' && picked) return startPicking(false);
	if (e.key === 'Escape') return view === 'player' ? closePlayer() : only && visit(only.album != null ? 'albums' : 'games');
	if (view !== 'player') return;
	if (e.key === ' ' && !e.target.closest('button')) { e.preventDefault(); player.toggle?.(); }
	if (e.key === 'ArrowLeft') player.skip?.(-5);
	if (e.key === 'ArrowRight') player.skip?.(5);
	if (e.key === 's' && !e.ctrlKey) player.cutHere?.();
	if (e.key === 'Delete') player.dropHere?.();
	if (e.key === 'b' && !e.ctrlKey) player.mark?.();
	if (e.key === 'm' && !e.ctrlKey) player.mute?.();
	if (e.key === 'PageUp') player.turn(-1);
	if (e.key === 'PageDown') player.turn(1);
});
addEventListener('contextmenu', e => { if (!e.target.closest('input')) e.preventDefault(); });
// The side buttons would go back a page.
addEventListener('mouseup', e => { if (e.button > 2) e.preventDefault(); });
addEventListener('dragstart', e => e.preventDefault());

function toast({ text, good }) {
	const note = el(`div.toast${good ? '' : '.bad'}`, {}, icon(good ? 'check' : 'x'), el('span', {}, text));
	$('#toasts').append(note);
	setTimeout(() => { note.classList.add('gone'); setTimeout(() => note.remove(), 300); }, good ? 3000 : 7000);
}
/** Colors, contrast, motion and language of the whole page. */
function dress() {
	root.dataset.theme = S.theme;
	root.toggleAttribute('data-contrast', S.contrast);
	root.toggleAttribute('data-calm', S.calm);
	root.toggleAttribute('data-names', S.names);
	root.lang = S.language;
}

/** What the program calls. */
window.klips = {
	settings(news) {
		const { settings, ...rest } = news, first = !S;
		const same = !first && JSON.stringify(settings) === sent && JSON.stringify(around.taken) === JSON.stringify(rest.taken);
		Object.assign(around, rest);
		S = settings;
		sent = JSON.stringify(S);
		if (same) return;
		dress();
		buildBar();
		if (first) go('library');
		else if (view === 'settings') showSettings();
	},
	encoders(found) { around.encoders = found; if (view === 'settings') showSettings(); },
	devices(found) { Object.assign(around, found); if (view === 'settings') showSettings(); },
	files(news) {
		disk = news;
		if (!S) return;
		if (view === 'settings') return showSettings();
		if (view !== 'player') return showLibrary();
		const fresh = disk.files.find(f => f.name === playing.name);
		if (fresh) { playing = fresh; $('#player').refresh?.(); }
	},
	state(news) {
		const other = news.game !== state.game || news.live !== state.live;
		state = news;
		if (!S) return;
		if (other && view === 'settings') showSettings();
		showBar();
	},
	clipping(seconds) {
		for (const button of document.querySelectorAll('#actions .clip')) if (Number(button.dataset.seconds) === seconds && !still()) button.animate([{ transform: 'scale(1)' }, { transform: 'scale(.9)' }, { transform: 'scale(1)' }], { duration: 260, easing: 'ease-out' });
	},
	sounds({ name }) { $('#player').voices?.(name); },
	renamed({ from, to }) {
		if (playing?.name !== from) return;
		playing = disk.files.find(f => f.name === to) ?? { ...playing, name: to };
		$('#player').renamed?.();
	},
	toast,
};
ask('ready');
