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
const old = (file, env) => Date.now() - file.uploaded > env.DAYS * 864e5;
/** Removes what is too old and says how many bytes are left, in total and from one person. */
async function tidy(env, from) {
	let all = 0, theirs = 0, cursor;
	do {
		const page = await env.CLIPS.list({ cursor, include: ['customMetadata'] });
		const gone = page.objects.filter(file => old(file, env));
		if (gone.length) await env.CLIPS.delete(gone.map(file => file.key));
		for (const file of page.objects) {
			if (gone.includes(file)) continue;
			all += file.size;
			if (from && file.customMetadata?.from === from) theirs += file.size;
		}
		cursor = page.truncated ? page.cursor : undefined;
	} while (cursor);
	return { all, theirs };
}
const number = (request, name) => Math.min(8192, Math.max(1, Number.parseInt(request.headers.get(name)) || 1));

/** Short words from a header, kept with percent signs: R2 has room for 2 KB of notes. */
function words(request, name, most) {
	let given = request.headers.get(name) ?? '';
	try { given = decodeURIComponent(given); } catch {}
	return encodeURIComponent([...given.replace(/\s+/g, ' ').trim()].slice(0, most).join('').toWellFormed());
}
/** The card Discord shows: docs.discord.com/developers/link-previews/component-embeds */
function card(link, title, about) {
	const plain = words => words.replace(/[\\*_~`|>#\[\]()<@:-]/g, '\\$&');
	const button = (label, url) => ({ type: 2, style: 5, label, url });
	const component = {
		type: 17, accent_color: 0xffc52e, components: [
			{ type: 10, content: `**${plain(title)}**${about && `\n${plain(about)}`}` },
			{ type: 12, items: [{ media: { url: `${link}.mp4` } }] },
			{ type: 1, components: [button('Watch in browser', link), button('Download', `${link}.mp4?download`)] },
		],
	};
	return JSON.stringify({ component }).replaceAll('<', '\\u003c');
}

async function add(request, env, url, by) {
	const size = Number(request.headers.get('content-length'));
	if (!size || !request.body) return text(411, 'The size is missing.');
	// shortcut: clips sent in the same second do not see each other, count in a Durable Object when that gets used against us.
	const from = await person(request, env), { all, theirs } = await tidy(env, from);
	if (all + size > env.LIMIT_GB * 1e9) return text(507, 'The server is full.');
	if (theirs + size > env.PERSON_GB * 1e9) return text(429, 'Too many links from one person.');
	const id = [...crypto.getRandomValues(new Uint8Array(12))].map(n => 'abcdefghijkmnpqrstuvwxyz23456789'[n % 32]).join('');
	await env.CLIPS.put(`${id}.mp4`, request.body, { customMetadata: { by, from, title: words(request, 'x-title', 80) || 'Clip', game: words(request, 'x-game', 40), player: words(request, 'x-player', 32), width: `${number(request, 'x-width')}`, height: `${number(request, 'x-height')}` } });
	return text(201, `${url.origin}/${id}`);
}
async function show(env, url, id) {
	const file = await env.CLIPS.head(`${id}.mp4`);
	if (!file || old(file, env)) return text(404, 'This clip is gone. Links work for a few days.');
	const { width, height } = file.customMetadata;
	const [name, player, game] = ['title', 'player', 'game'].map(key => decodeURIComponent(file.customMetadata[key] ?? ''));
	const link = `${url.origin}/${id}`, about = [player, game].filter(Boolean).join(' · '), title = safe(name);
	return new Response(`<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<meta name="robots" content="noindex">
<title>${title}</title>
<script id="discord:component-embed" type="application/json">${card(link, name, about)}</script>
<meta name="theme-color" content="#ffc52e">
<meta property="og:type" content="video.other">
<meta property="og:site_name" content="Klips">
<meta property="og:title" content="${title}">
<meta property="og:url" content="${link}">
<meta property="og:image" content="${link}.jpg">
<meta property="og:video" content="${link}.mp4">
<meta property="og:video:secure_url" content="${link}.mp4">
<meta property="og:video:type" content="video/mp4">
<meta property="og:video:width" content="${width}">
<meta property="og:video:height" content="${height}">
<meta name="twitter:card" content="player">
<meta name="twitter:player:stream" content="${link}.mp4">
<style>
body { margin: 0; min-height: 100vh; display: grid; place-content: center; gap: 14px; background: #15171b; color: #f4f5f7; font: 600 18px "Segoe UI", system-ui, sans-serif; }
video { max-width: 100vw; max-height: 84vh; background: #000; }
h1 { font-size: 20px; margin: 0 14px; }
p { font-weight: 400; margin: -8px 14px 0; color: #b9bdc6; }
a { color: #ffc52e; }
</style>
<video src="/${id}.mp4" poster="/${id}.jpg" controls autoplay muted playsinline></video>
<h1>${title}</h1>
<p>${about && `${safe(about)} · `}<a href="/${id}.mp4?download">Download</a></p>
</html>`, { headers: { 'content-type': 'text/html; charset=utf-8', 'content-security-policy': "default-src 'none'; style-src 'unsafe-inline'; media-src 'self'; img-src 'self'" } });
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
		const [, id, type] = /^\/([a-z2-9]{12})(?:\.(mp4|jpg))?$/.exec(url.pathname) ?? [];
		if (method === 'GET' || method === 'HEAD') {
			if (!id) return text(404, 'Klips');
			return type ? send(request, env, `${id}.${type}`, type) : show(env, url, id);
		}
		const by = await owner(request);
		if (!env.KEY || !by) return text(403, 'Wrong key.');
		if (method === 'PUT' && url.pathname === '/new') return add(request, env, url, by);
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
