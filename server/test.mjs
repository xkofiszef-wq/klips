// Attacks the server with a pretend bucket: node --test server/test.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import server from './src/index.js';

const SITE = 'https://klips.test', MB = 1e6;

/** Like R2, but keeps only the first bytes and the size that was promised. */
function bucket() {
	const files = new Map();
	return {
		files, calls: 0,
		async list({ prefix = '' }) { this.calls++; await null; return { objects: [...files].filter(([key]) => key.startsWith(prefix)).map(([key, file]) => ({ key, ...file })), truncated: false }; },
		async head(key) { this.calls++; return files.get(key) ?? null; },
		async get(key, { range }) { this.calls++; const file = files.get(key); return file && { text: async () => file.start.slice(range.offset, range.offset + range.length) }; },
		async put(key, body, more) { this.calls++; const size = this.next, start = await new Response(body).text(); await sleep(5); files.set(key, { start, size, uploaded: Date.now(), ...more }); },
		async delete(keys) { this.calls++; for (const key of [keys].flat()) files.delete(key); },
	};
}
function world() {
	const CLIPS = bucket(), env = { CLIPS, KEY: 'secret', LIMIT_GB: '9', PERSON_GB: '2', PERSON_CLIPS: '40', DAYS: '3', REPORTS: '3' };
	const ask = (method, path, address, size, body = '\0\0\0 ftypisom', key = 'a') => {
		if (size) CLIPS.next = size;
		const headers = { authorization: `Bearer ${key.repeat(32)}`, 'cf-connecting-ip': address, 'content-length': `${size ?? 0}` };
		return server.fetch(new Request(SITE + path, { method, headers, body: method === 'PUT' ? body : undefined }), env);
	};
	const used = () => [...CLIPS.files.values()].reduce((all, file) => all + file.size, 0);
	const report = (path, address, origin = SITE) => server.fetch(new Request(SITE + path, { method: 'POST', headers: { origin, 'cf-connecting-ip': address } }), env);
	return { CLIPS, env, ask, used, report, send: (address, size = 90 * MB, body) => ask('PUT', '/new', address, size, body) };
}

test('a normal clip comes and goes', async () => {
	const { ask, send, CLIPS } = world(), answer = await send('1.0.0.1');
	assert.equal(answer.status, 201);
	const path = new URL(await answer.text()).pathname;
	assert.equal((await ask('DELETE', path, '1.0.0.1', 0, undefined, 'b')).status, 403);
	assert.equal(CLIPS.files.size, 1);
	assert.equal((await ask('DELETE', path, '1.0.0.1')).status, 200);
	assert.equal(CLIPS.files.size, 0);
});

test('one person cannot pass the limit, also with everything at once', async () => {
	const { send, used } = world();
	for (let i = 0; i < 30; i++) await send('2.0.0.1');
	assert.ok(used() > 1.8e9 && used() <= 2e9, `${used()}`);
	const other = world();
	await Promise.all(Array.from({ length: 90 }, () => other.send('2.0.0.2')));
	assert.ok(other.used() <= 2e9, `${other.used()}`);
});

test('many small clips stop too', async () => {
	const { send, CLIPS } = world();
	for (let i = 0; i < 50; i++) await send('3.0.0.1', MB);
	assert.equal(CLIPS.files.size, 40);
});

test('ten people cannot fill the server', async () => {
	const { send, used } = world();
	for (let who = 1; who <= 10; who++) for (let i = 0; i < 25; i++) await send(`4.0.0.${who}`);
	assert.ok(used() < 8.9e9, `${used()}`);
	assert.equal((await send('4.0.1.1')).status, 201);
});

test('only videos get in', async () => {
	const { send, CLIPS } = world();
	assert.equal((await send('5.0.0.1', MB, 'MZ this is a program')).status, 415);
	assert.equal(CLIPS.files.size, 0);
});

test('asking all the time costs nothing', async () => {
	const { ask, CLIPS } = world();
	for (let i = 0; i < 100; i++) await ask('DELETE', '/aaaaaaaaaaaa', '6.0.0.1');
	const before = CLIPS.calls;
	assert.equal((await ask('DELETE', '/aaaaaaaaaaaa', '6.0.0.1')).status, 429);
	assert.equal(CLIPS.calls, before);
	assert.equal((await ask('DELETE', '/aaaaaaaaaaaa', '6.0.0.2')).status, 200);
});

test('three people can report a clip away, one cannot', async () => {
	const { send, report, CLIPS } = world(), path = new URL(await (await send('8.0.0.1')).text()).pathname;
	const there = () => [...CLIPS.files.keys()].some(key => key.endsWith('.mp4'));
	for (let i = 0; i < 5; i++) assert.equal((await report(path, '8.0.0.2')).status, 303);
	for (let i = 3; i < 9; i++) assert.equal((await report(path, `8.0.0.${i}`, 'https://evil.test')).status, 403);
	await report(path, '8.0.0.3');
	assert.ok(there());
	await report(path, '8.0.0.4');
	assert.ok(!there());
	const before = CLIPS.files.size;
	await report(path, '8.0.0.5');
	assert.equal(CLIPS.files.size, before);
});

test('the old address takes nothing', async () => {
	const { env, send } = world();
	env.MOVED = 'https://klips-gg.pages.dev';
	assert.equal((await send('7.0.0.1')).status, 410);
});
