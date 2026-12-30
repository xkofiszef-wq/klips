// Keeps shared clips and shows them, also inside Discord. Anybody with Klips can add one, only the same Klips can remove it.

const text = (status, words) => new Response(words, { status, headers: { 'content-type': 'text/plain; charset=utf-8' } });
const safe = words => words.replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);
const TYPES = { mp4: 'video/mp4', jpg: 'image/jpeg' };

async function digest(words) {
	const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(words));
	return [...new Uint8Array(bytes)].map(b => b.toString(16).padStart(2, '0')).join('').slice(0, 32);
}
/** Every Klips makes its own key. Only the same key can change or remove a clip. */
async function owner(request) {
	const key = /^Bearer ([\w-]{32,100})$/.exec(request.headers.get('authorization') ?? '')?.[1];
	return key && digest(key);
}
/** Tells people apart without keeping their address: nobody can turn it back without the secret KEY. */
function person(request, env) {
	const address = request.headers.get('cf-connecting-ip') ?? '';
	// One home has a whole range of the long addresses.
	return digest(`${env.KEY} ${address.includes(':') ? address.split(':').slice(0, 4).join(':') : address}`);
}
// Without DAYS nothing is old, so a lost setting never deletes clips.
const old = (file, env) => env.DAYS > 0 && Date.now() - file.uploaded > env.DAYS * 864e5;
/** Removes what is too old and says how many bytes are left, in total and from one person, and how many clips that person has. */
async function tidy(env, from) {
	let all = 0, theirs = 0, clips = 0, cursor;
	do {
		const page = await env.CLIPS.list({ cursor, include: ['customMetadata'] });
		const gone = page.objects.filter(file => old(file, env));
		if (gone.length) await env.CLIPS.delete(gone.map(file => file.key));
		for (const file of page.objects) {
			if (gone.includes(file)) continue;
			all += file.size;
			if (from && file.customMetadata?.from === from) theirs += file.size, clips++;
		}
		cursor = page.truncated ? page.cursor : undefined;
	} while (cursor);
	return { all, theirs, clips };
}
/** Nobody gets more than a quarter of what the others left, so a few people cannot fill the server. */
function full({ all, theirs, clips }, env) {
	const room = env.LIMIT_GB * 1e9 - all;
	if (room < 0) return text(507, 'The server is full.');
	if (clips > env.PERSON_CLIPS || theirs > Math.min(env.PERSON_GB * 1e9, (room + theirs) / 4)) return text(429, 'Too many links from one person.');
}
let asked = new Map(), since = 0;
/** shortcut: every machine of Cloudflare counts alone and forgets, use its rate limiting rules once Klips has its own domain. */
function tooOften(from) {
	if (Date.now() - since > 6e5) [asked, since] = [new Map(), Date.now()];
	asked.set(from, (asked.get(from) ?? 0) + 1);
	return asked.get(from) > 100;
}
const number = (request, name) => Math.min(8192, Math.max(1, Number.parseInt(request.headers.get(name)) || 1));

/** Short words from a header, kept with percent signs: R2 has room for 2 KB of notes. */
function words(request, name, most) {
	let given = request.headers.get(name) ?? '';
	try { given = decodeURIComponent(given); } catch {}
	return encodeURIComponent([...given.replace(/\s+/g, ' ').trim()].slice(0, most).join('').toWellFormed());
}
/** "Dying Light: The Beast" is dying-light-the-beast in the address. */
const slug = game => game.toLowerCase().replaceAll('ł', 'l').normalize('NFD').replace(/[\u0300-\u036f'’]/g, '').replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'game';
const place = (url, clip, id) => `${url.origin}/games/${slug(decodeURIComponent(clip.game ?? ''))}/clips/${id}`;
/** The card Discord shows: docs.discord.com/developers/link-previews/component-embeds */
function card(link, raw, title, about) {
	const plain = words => words.replace(/[\\*_~`|>#\[\]()<@:-]/g, '\\$&');
	const button = (label, url) => ({ type: 2, style: 5, label, url });
	const component = {
		type: 17, accent_color: 0xff5232, components: [
			{ type: 10, content: `**${plain(title)}**${about && `\n${plain(about)}`}` },
			{ type: 12, items: [{ media: { url: `${raw}.mp4` } }] },
			{ type: 1, components: [button('Watch in browser', link), button('Download', `${raw}.mp4?download`)] },
		],
	};
	return JSON.stringify({ component }).replaceAll('<', '\\u003c');
}

async function add(request, env, url, by, from) {
	const size = Number(request.headers.get('content-length'));
	if (!size || !request.body) return text(411, 'The size is missing.');
	const { all, theirs, clips } = await tidy(env, from), before = full({ all: all + size, theirs: theirs + size, clips: clips + 1 }, env);
	if (before) return before;
	const id = [...crypto.getRandomValues(new Uint8Array(12))].map(n => 'abcdefghijkmnpqrstuvwxyz23456789'[n % 32]).join('');
	const clip = { by, from, title: words(request, 'x-title', 80) || 'Clip', game: words(request, 'x-game', 40), player: words(request, 'x-player', 32), width: `${number(request, 'x-width')}`, height: `${number(request, 'x-height')}` };
	const file = `${id}.mp4`;
	await env.CLIPS.put(file, request.body, { customMetadata: clip });
	const start = await env.CLIPS.get(file, { range: { offset: 4, length: 4 } });
	// Clips sent in the same second see each other only now.
	const after = await start?.text() === 'ftyp' ? full(await tidy(env, from), env) : text(415, 'This is not a video.');
	if (after) {
		await env.CLIPS.delete(file);
		return after;
	}
	return text(201, place(url, clip, id));
}
const HEADERS = { 'content-type': 'text/html; charset=utf-8', vary: 'accept-language', 'content-security-policy': "default-src 'none'; style-src 'self'; font-src 'self'; media-src 'self'; img-src 'self'; base-uri 'none'; form-action 'self'" };
/** One page in the look of public/style.css. */
const page = (polish, title, head, body, status = 200) => new Response(`<!doctype html>
<html lang="${polish ? 'pl' : 'en'}" data-theme="bottle">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<meta name="robots" content="noindex">
<title>${title}</title>
${head}
<link rel="icon" href="/icon.svg" type="image/svg+xml">
<link rel="stylesheet" href="/style.css">
<body class="clip">
<header class="bar"><div class="wide"><a class="mark" href="/"><img src="/icon.svg" alt="" width="28" height="28">Klips</a></div></header>
${body}
</body>
</html>`, { status, headers: HEADERS });
const speaksPolish = request => /^pl\b/i.test(request.headers.get('accept-language') ?? '');
const gone = polish => page(polish, 'Klips', '', `<main class="wide gone">
<h1>${polish ? 'Tego klipu już nie ma' : 'This clip is gone'}</h1>
<p>${polish ? 'Linki działają 3 dni. Poproś o nowy.' : 'Links work for 3 days. Ask for a new one.'}</p>
<a class="act" href="/">${polish ? 'Co to jest Klips?' : 'What is Klips?'}</a>
</main>`, 404);

/** Each person counts once. When REPORTS people say that a clip should not be here, it goes away. */
async function report(request, env, url, id) {
	// Only from our own page, so another site cannot make its visitors report.
	if (!env.KEY || request.headers.get('origin') !== url.origin) return text(403, 'Report it on the page of the clip.');
	const from = await person(request, env);
	if (tooOften(from)) return text(429, 'Too many requests.');
	const file = await env.CLIPS.head(`${id}.mp4`);
	if (file) {
		await env.CLIPS.put(`reports/${id}/${from}`, '');
		const { objects } = await env.CLIPS.list({ prefix: `reports/${id}/` });
		if (objects.length >= env.REPORTS) await env.CLIPS.delete([`${id}.mp4`, `${id}.jpg`]);
	}
	return Response.redirect(`${url.origin}${url.pathname}?reported`, 303);
}

async function show(request, env, url, id) {
	const file = await env.CLIPS.head(`${id}.mp4`), polish = speaksPolish(request);
	if (!file || old(file, env)) return gone(polish);
	const { width, height } = file.customMetadata;
	const [name, player, game] = ['title', 'player', 'game'].map(key => decodeURIComponent(file.customMetadata[key] ?? ''));
	const link = place(url, file.customMetadata, id), about = [player, game].filter(Boolean).join(' · '), title = safe(name);
	// Short links from before, and links with another game in them.
	if (url.origin + url.pathname !== link) return Response.redirect(link, 302);
	const raw = `${url.origin}/${id}`, left = Math.max(1, Math.ceil((env.DAYS * 864e5 - (Date.now() - file.uploaded)) / 36e5));
	const ends = polish ? `Zniknie za ${left} godz.` : `Gone in ${left} ${left === 1 ? 'hour' : 'hours'}`;
	return page(polish, title, `<script id="discord:component-embed" type="application/json">${card(link, raw, name, about)}</script>
<meta name="theme-color" content="#ff5232">
<meta property="og:type" content="video.other">
<meta property="og:site_name" content="Klips">
<meta property="og:title" content="${title}">
<meta property="og:url" content="${link}">
<meta property="og:image" content="${raw}.jpg">
<meta property="og:video" content="${raw}.mp4">
<meta property="og:video:secure_url" content="${raw}.mp4">
<meta property="og:video:type" content="video/mp4">
<meta property="og:video:width" content="${width}">
<meta property="og:video:height" content="${height}">
<meta name="twitter:card" content="player">
<meta name="twitter:player:stream" content="${raw}.mp4">`, `<main class="wide">
<video src="/${id}.mp4" poster="/${id}.jpg" width="${width}" height="${height}" controls autoplay muted playsinline></video>
<div class="about">
<div><h1>${title}</h1><p>${player && `<b>${safe(player)}</b>`}${game && `<span>${safe(game)}</span>`}<span>${ends}</span></p></div>
<a class="act main" href="/${id}.mp4?download">${polish ? 'Pobierz' : 'Download'}</a>
</div>
${url.search === '?reported' ? `<p class="report" role="status">${polish ? 'Dzięki, zgłoszenie doszło.' : 'Thanks, we got your report.'}</p>` : `<details class="report"><summary>${polish ? 'Zgłoś ten klip' : 'Report this clip'}</summary>
<form method="post"><p>${polish ? `Zgłoś, jeśli tego filmu nie powinno tu być. Klip znika, gdy zgłoszą go ${env.REPORTS} osoby.` : `Report it if this video should not be here. A clip goes away when ${env.REPORTS} people report it.`}</p>
<button class="act">${polish ? 'Wyślij zgłoszenie' : 'Send the report'}</button></form></details>`}
</main>`);
}
async function send(request, env, key, type) {
	const range = request.headers.has('range');
	const file = await env.CLIPS.get(key, { range: request.headers, onlyIf: request.headers }).catch(() => undefined);
	if (file === undefined) return text(416, 'There is no such part.');
	if (!file || old(file, env)) return text(404, 'This clip is gone.');
	const headers = new Headers({ 'content-type': TYPES[type], 'accept-ranges': 'bytes', etag: file.httpEtag, 'cache-control': 'public, max-age=3600', 'x-content-type-options': 'nosniff' });
	if (new URL(request.url).search === '?download') headers.set('content-disposition', 'attachment; filename="klip.mp4"');
	if (!file.body) return new Response(null, { status: 304, headers });
	if (range && file.range) {
		const { offset = 0, length = file.size - offset } = file.range;
		headers.set('content-range', `bytes ${offset}-${offset + length - 1}/${file.size}`);
		headers.set('content-length', length);
		return new Response(file.body, { status: 206, headers });
	}
	headers.set('content-length', file.size);
	return new Response(file.body, { headers });
}

export default {
	scheduled: (_, env) => tidy(env),
	async fetch(request, env) {
		const url = new URL(request.url), { method } = request;
		const [, id, type] = /^\/(?:games\/[a-z0-9-]+\/clips\/)?([a-z2-9]{12})(?:\.(mp4|jpg))?$/.exec(url.pathname) ?? [];
		if (method === 'GET' || method === 'HEAD') {
			if (env.MOVED) return Response.redirect(env.MOVED + url.pathname + url.search, 302);
			if (!id) return url.pathname.startsWith('/games') ? Response.redirect(`${url.origin}/`, 302) : gone(speaksPolish(request));
			return type ? send(request, env, `${id}.${type}`, type) : show(request, env, url, id);
		}
		if (env.MOVED) return text(410, 'Get the newest Klips.');
		if (method === 'POST' && id && !type) return report(request, env, url, id);
		const by = await owner(request), from = await person(request, env);
		if (!env.KEY || !by) return text(403, 'Wrong key.');
		if (tooOften(from)) return text(429, 'Too many requests.');
		if (method === 'PUT' && url.pathname === '/new') return add(request, env, url, by, from);
		if (!id) return text(400, 'Klips does not know this request.');
		const clip = await env.CLIPS.head(`${id}.mp4`);
		if (!clip) return method === 'DELETE' ? text(200, 'ok') : text(404, 'This clip is gone.');
		if (clip.customMetadata.by !== by) return text(403, 'This clip came from another Klips.');
		if (method === 'PUT' && type === 'jpg' && Number(request.headers.get('content-length')) < 2e6) {
			await env.CLIPS.put(`${id}.jpg`, request.body);
			return text(201, 'ok');
		}
		if (method === 'DELETE' && !type) {
			await env.CLIPS.delete([`${id}.mp4`, `${id}.jpg`]);
			return text(200, 'ok');
		}
		return text(400, 'Klips does not know this request.');
	},
};
