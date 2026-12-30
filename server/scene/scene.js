// The moving picture behind the home page: a big F8 key with a tape inside. Scrolling moves it from one part of the page to the next.
// Build: npm install && npm run build (in the server folder). The result is public/scene.js.
import {
	BufferAttribute, BufferGeometry, CanvasTexture, CatmullRomCurve3, DirectionalLight, DoubleSide, ExtrudeGeometry, Group,
	Matrix4, Mesh, MeshBasicMaterial, MeshStandardMaterial, NoToneMapping, PCFShadowMap, PerspectiveCamera, PlaneGeometry, PMREMGenerator, Raycaster,
	Scene, ShadowMaterial, Shape, ShapeGeometry, SRGBColorSpace, TextureLoader, Vector2, Vector3, VideoTexture, WebGLRenderer,
} from 'three';
import { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js';

const { sin, cos, min, max, floor, PI, abs, sqrt } = Math;
const clamp = (x, a = 0, b = 1) => min(b, max(a, x)), mix = (a, b, t) => a + (b - a) * t;
const ease = t => (t = clamp(t), t * t * (3 - 2 * t)), part = (t, a, b) => ease((t - a) / (b - a));

const BONE = '#fff0e0', INK = '#1c0f12', RED = '#ff5232', LIME = '#c9f52c', GOLD = '#ffc52e';
const calm = matchMedia('(prefers-reduced-motion: reduce)');
// The same condition as in style.css: the words go above the picture.
const upright = matchMedia('(max-aspect-ratio: 1/1)');
const root = document.documentElement, canvas = document.getElementById('scene');
const beats = [...document.querySelectorAll('[data-beat]')];

const renderer = new WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: 'high-performance' });
renderer.toneMapping = NoToneMapping;
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = PCFShadowMap;
const scene = new Scene(), camera = new PerspectiveCamera(26, 1, 1, 90);
scene.environment = new PMREMGenerator(renderer).fromScene(new RoomEnvironment(), .03).texture;
scene.environmentIntensity = .5;
const sun = new DirectionalLight('#fff6e8', 1.75);
sun.position.set(-5, 13, 7);
sun.castShadow = true;
sun.shadow.mapSize.set(2048, 2048);
Object.assign(sun.shadow.camera, { left: -13, right: 13, top: 11, bottom: -11, near: 1, far: 36 });
sun.shadow.radius = 5;
sun.shadow.normalBias = .03;
scene.add(sun);
const plastic = (color, more = {}) => new MeshStandardMaterial({ color, roughness: .42, metalness: 0, ...more });
const solid = (geometry, material) => Object.assign(new Mesh(geometry, material), { castShadow: true, receiveShadow: true });
const picture = texture => Object.assign(texture, { colorSpace: SRGBColorSpace, anisotropy: 8 });

/* ---------- Shapes ---------- */

/** Rings of a rounded square, one above another: [half of the width, height, how square]. */
function loft(rings, around = 144) {
	const at = [], uv = [], index = [], wide = max(...rings.map(r => r[0]));
	rings.forEach(([half, y, square = 5], i) => {
		for (let j = 0; j < around; j++) {
			const a = j / around * 2 * PI, c = cos(a), s = sin(a);
			const r = half / (abs(c) ** square + abs(s) ** square) ** (1 / square);
			at.push(r * c, typeof y === 'function' ? y(r * c, r * s) : y, r * s);
			uv.push(.5 + r * c / wide / 2, .5 - r * s / wide / 2);
			if (!i) continue;
			const a0 = (i - 1) * around + j, a1 = (i - 1) * around + (j + 1) % around;
			index.push(a0, a0 + around, a1, a1, a0 + around, a1 + around);
		}
	});
	const geometry = new BufferGeometry();
	geometry.setAttribute('position', new BufferAttribute(new Float32Array(at), 3));
	geometry.setAttribute('uv', new BufferAttribute(new Float32Array(uv), 2));
	geometry.setIndex(index);
	geometry.computeVertexNormals();
	return geometry;
}
/** A round corner between two directions of a profile. */
const bend = (x, y, r, from, to, square, steps = 7) => Array.from({ length: steps + 1 }, (_, i) => {
	const a = mix(from, to, i / steps);
	return [x + r * cos(a), y + r * sin(a), square];
});
function plate(w, h, r, deep, bevel = .05) {
	const s = new Shape(), x = w / 2, y = h / 2;
	s.moveTo(-x + r, -y).lineTo(x - r, -y).absarc(x - r, -y + r, r, -PI / 2, 0).lineTo(x, y - r).absarc(x - r, y - r, r, 0, PI / 2).lineTo(-x + r, y).absarc(-x + r, y - r, r, PI / 2, PI).lineTo(-x, -y + r).absarc(-x + r, -y + r, r, PI, PI * 1.5);
	if (!deep) {
		const flat = new ShapeGeometry(s, 16), p = flat.attributes.position, uv = flat.attributes.uv;
		for (let i = 0; i < p.count; i++) uv.setXY(i, p.getX(i) / w + .5, p.getY(i) / h + .5);
		return flat;
	}
	return new ExtrudeGeometry(s, { depth: deep, bevelSize: bevel, bevelThickness: bevel, bevelSegments: 5, curveSegments: 16 }).translate(0, 0, -deep / 2);
}

/* ---------- The key ---------- */

const key = new Group(), cap = new Group(), CAP_UP = 1.02;
const dish = (x, z) => 1.72 - .17 * clamp(1 - (x * x + z * z) / 3);
const capShape = loft([
	[.01, 1.2], [1.25, 1.2], [1.62, .02], ...bend(1.86, .06, .06, PI, 2 * PI, 5), // the inside and the lower edge
	...Array.from({ length: 9 }, (_, i) => [mix(1.92, 1.62, (i / 8) ** .85), mix(.1, 1.44, i / 8), mix(6, 5, i / 8)]),
	...bend(1.4, 1.5, .22, .1, PI / 2, 4.6, 9),
	...Array.from({ length: 16 }, (_, i) => [mix(1.36, .004, i / 15), dish, mix(4.6, 2.4, i / 15)]),
]);
const face = document.createElement('canvas');
face.width = face.height = 1024;
const faceTexture = picture(new CanvasTexture(face));
function letters() {
	const pen = face.getContext('2d');
	pen.fillStyle = BONE;
	pen.fillRect(0, 0, 1024, 1024);
	pen.fillStyle = RED;
	pen.fontStretch = 'expanded';
	pen.font = '700 400px Archivo, sans-serif';
	pen.textAlign = 'center';
	pen.textBaseline = 'middle';
	pen.fillText('F8', 512, 535);
	faceTexture.needsUpdate = true;
	awake();
}
const capMesh = solid(capShape, plastic('#fff', { map: faceTexture, roughness: .36, side: DoubleSide }));
cap.add(capMesh);
const house = solid(loft([
	[.01, .12], [2.02, .12], [2.06, .2], [2.06, .95], ...bend(2.16, .98, .1, PI, .15, 6),
	...bend(2.26, .2, .2, -.05, -PI / 2, 6), [.01, 0],
].reverse()), plastic(INK, { roughness: .5, side: DoubleSide }));
const spool = solid(loft([[.42, .12, 2], [.42, 1.22, 2], [.3, 1.3, 2], [.01, 1.3, 2]], 48), plastic(RED));
const slot = solid(plate(.3, 1.3, .13, .5, .04).rotateY(PI / 2), plastic(INK, { roughness: .5 }));
slot.position.set(2.24, .72, .55);
key.add(cap, house, spool, slot);
scene.add(key);

/* ---------- The tape ---------- */

const COUNT = 46, PIECES = 8, PITCH = 1.42, HIGH = 1.06, ALL = 12;
/** A line cut into even steps, so any distance along it can be read at once. */
function road(points) {
	const line = new CatmullRomCurve3(points, false, 'centripetal');
	line.arcLengthDivisions = 2400;
	const long = line.getLength(), steps = 1400, at = line.getSpacedPoints(steps), way = new Vector3();
	return { long, read(s, out) {
		const x = clamp(s / long) * steps, i = min(steps - 1, floor(x));
		out.lerpVectors(at[i], at[i + 1], x - i);
		// Past the ends it goes straight on.
		const over = s < 0 ? s : max(0, s - long);
		if (over) out.addScaledVector(way.subVectors(at[s < 0 ? 1 : steps], at[s < 0 ? 0 : steps - 1]).normalize(), over);
		return out;
	} };
}
const wound = [];
for (let a = 0; a < 2 * PI * 5; a += .35) wound.push(new Vector3((.55 + a * .031) * sin(a), .72, -(.55 + a * .031) * cos(a)));
const tape = road([...wound,
	new Vector3(1.45, .72, .5), new Vector3(2.3, .72, .55), new Vector3(3.3, .74, .7), new Vector3(4.15, .8, 1.5), new Vector3(4.05, .8, 2.7), new Vector3(3, .74, 3.5),
	new Vector3(1, .66, 4), new Vector3(-1.6, .6, 4.3), new Vector3(-4.4, .6, 4.5), new Vector3(-7.4, .6, 4.7), new Vector3(-11, .6, 5), new Vector3(-16, .6, 5.6),
]);

const film = new BufferGeometry(), points = COUNT * (PIECES + 1) * 2;
film.setAttribute('position', new BufferAttribute(new Float32Array(points * 3), 3));
film.setAttribute('normal', new BufferAttribute(new Float32Array(points * 3), 3));
film.setAttribute('uv', new BufferAttribute(new Float32Array(points * 2), 2));
{
	const index = [];
	for (let k = 0; k < COUNT; k++) for (let j = 0; j < PIECES; j++) {
		const a = (k * (PIECES + 1) + j) * 2;
		index.push(a, a + 2, a + 1, a + 1, a + 2, a + 3);
	}
	film.setIndex(index);
}
const CELL = [512, 384], sheet = document.createElement('canvas');
[sheet.width, sheet.height] = [CELL[0] * 4, CELL[1] * 3];
const sheetTexture = picture(new CanvasTexture(sheet));
const filmMesh = solid(film, new MeshStandardMaterial({ map: sheetTexture, emissive: '#fff', emissiveMap: sheetTexture, emissiveIntensity: .55, roughness: .34, alphaTest: .5, alphaToCoverage: true, side: DoubleSide }));
filmMesh.frustumCulled = false;
scene.add(filmMesh);
const frames = new Image();
frames.onload = () => {
	const pen = sheet.getContext('2d'), [w, h] = CELL, holes = 6;
	pen.fillStyle = INK;
	pen.fillRect(0, 0, sheet.width, sheet.height);
	for (let i = 0; i < ALL; i++) {
		const x = i % 4 * w, y = floor(i / 4) * h;
		pen.save();
		pen.beginPath();
		pen.roundRect(x + 14, y + 58, w - 28, h - 116, 14);
		pen.clip();
		pen.drawImage(frames, i % 4 * 448, floor(i / 4) * 252, 448, 252, x + 14, y + 56, w - 28, h - 112);
		pen.restore();
		pen.globalCompositeOperation = 'destination-out';
		for (let n = 0; n < holes; n++) for (const top of [16, h - 44]) {
			pen.beginPath();
			pen.roundRect(x + (n + .5) * w / holes - 18, y + top, 36, 28, 8);
			pen.fill();
		}
		pen.globalCompositeOperation = 'source-over';
	}
	sheetTexture.needsUpdate = true;
	awake();
};
frames.src = '/frames.webp';

const a = new Vector3(), b = new Vector3(), next = new Vector3(), up = new Vector3(), along = new Vector3(), out = new Vector3(), turn = new Matrix4();
/** Puts every picture of the tape where `where(distance, picture, part of it, point, up)` says. It gives back 0 for a hidden one. */
function lay(rolled, where) {
	const at = film.attributes.position, normal = film.attributes.normal, uv = film.attributes.uv;
	const whole = floor(rolled / PITCH), rest = rolled - whole * PITCH;
	let v = 0;
	for (let k = 0; k < COUNT; k++) {
		const cell = (((whole - k) % ALL) + ALL) % ALL, cx = cell % 4, cy = floor(cell / 4);
		for (let j = 0; j <= PIECES; j++, v += 2) {
			const s = (k + j / PIECES) * PITCH + rest;
			const wide = where(s, k, j / PIECES, a, up) * HIGH;
			where(s + .02, k, j / PIECES + .02 / PITCH, next, b);
			along.subVectors(next, a).normalize();
			out.crossVectors(along, up).normalize();
			for (const side of [0, 1]) {
				const q = (side - .5) * wide;
				at.setXYZ(v + side, a.x + up.x * q, a.y + up.y * q, a.z + up.z * q);
				normal.setXYZ(v + side, out.x, out.y, out.z);
				uv.setXY(v + side, (cx + 1 - j / PIECES) / 4, 1 - (cy + 1 - side) / 3);
			}
		}
	}
	at.needsUpdate = normal.needsUpdate = uv.needsUpdate = true;
}

const floorMesh = new Mesh(new PlaneGeometry(90, 90).rotateX(-PI / 2), new ShadowMaterial({ opacity: .28 }));
floorMesh.receiveShadow = true;
scene.add(floorMesh);

/* ---------- The other things ---------- */

const load = new TextureLoader(), flat = map => new MeshBasicMaterial({ map, toneMapped: false });
const image = name => picture(load.load(name, awake));

/** The two ends of the clip, like in the editor. */
const grips = [0, 1].map(() => solid(plate(.3, 1.62, .13, .34, .05), plastic(GOLD, { roughness: .35 })));
scene.add(...grips);

/** A phone with the page of a clip. */
const phone = new Group();
phone.add(solid(plate(2.62, 5.5, .42, .2, .07), plastic(INK, { roughness: .3 })));
const glass = new Mesh(plate(2.5, 5.38, .38), flat(image('/phone.webp')));
glass.position.z = .175;
phone.add(glass);
scene.add(phone);
const clip = document.createElement('video');
Object.assign(clip, { muted: true, loop: true, playsInline: true, preload: 'none', src: '/van.mp4' });
clip.oncanplay = () => {
	if (moving) return;
	moving = new Mesh(plate(PLAYER.w, PLAYER.h, .11), flat(picture(new VideoTexture(clip))));
	moving.position.set(0, PLAYER.y, .18);
	phone.add(moving);
};
let moving;
// Where the video is on phone.webp, in the size of the glass.
const PLAYER = { w: 2.25, h: 1.265, y: 1.493 };

/** The window of Klips in its five sets of colours, one behind another. */
const THEMES = ['gold', 'bottle', 'petrol', 'pool', 'cherry'], windows = [];
function openWindows() {
	if (windows.length) return;
	const body = plate(7.72, 4.12, .2, .1, .04), pane = plate(7.6, 4.0, .16);
	THEMES.forEach((name, i) => {
		const one = new Group(), front = new Mesh(pane, flat(image(`/${name}.webp`)));
		front.position.z = .095;
		one.add(solid(body, plastic({ gold: '#26150c', bottle: '#08241a', petrol: '#042833', pool: '#17123d', cherry: '#2b0812' }[name], { roughness: .35 })), front);
		one.at = i;
		windows.push(one);
		scene.add(one);
	});
}

/** Memory: the towers are as high as the numbers beside them. Klips and Medal while waiting, then both with an open window. */
const towers = [[4, RED, -3.35], [430, '#0c2a10', -1.4], [110, RED, 1.4], [450, '#0c2a10', 3.35]].map(([much, color, x]) => {
	const h = much * .0105, r = min(.14, h / 2.2);
	const tower = solid(loft([[.01, 0], [.8, 0], ...bend(.86 - r, h - r, r, 0, PI / 2, 5), [.01, h]], 96), plastic(color, { roughness: .4 }));
	tower.position.x = x;
	scene.add(tower);
	return tower;
});

/* ---------- Where everything is ---------- */

let width = 1, height = 1, tall = false, spots = [], lower = [];
function measure() {
	width = canvas.clientWidth;
	height = canvas.clientHeight;
	tall = upright.matches;
	renderer.setPixelRatio(min(devicePixelRatio, tall ? 1.75 : 2));
	renderer.setSize(width, height, false);
	camera.aspect = width / height;
	spots = beats.map(beat => {
		const top = beat.getBoundingClientRect().top + scrollY;
		return [top, max(top + 1, top + beat.offsetHeight - innerHeight)];
	});
	// On phones the picture goes under the words. When they need more room than planned, it goes lower and gets smaller.
	lower = beats.map((beat, n) => {
		const say = beat.firstElementChild, last = [...say.children].findLast(e => e.offsetParent);
		return [tall ? max(0, (last.getBoundingClientRect().bottom - say.getBoundingClientRect().top) / height - VIEWS[n].words) : 0];
	});
	awake();
}
/** Which part of the page this is: 1.5 is half way from the second to the third. And how far inside each part. */
function place(y) {
	let p = 0;
	const inside = spots.map(([from, to], i) => {
		if (i && y > spots[i - 1][1]) p = i - 1 + clamp((y - spots[i - 1][1]) / max(1, from - spots[i - 1][1]));
		return clamp((y - from) / (to - from));
	});
	return [p, inside];
}
const between = (p, list) => {
	const i = min(list.length - 1, floor(p)), j = min(list.length - 1, i + 1), t = ease(p - i);
	return list[i].map((x, n) => mix(x, list[j][n], t));
};
// For each part: where the camera is, what it looks at, and how far the picture is moved aside (wide window) or down (phone).
const VIEWS = [
	{ from: [0, 9.2, 14.8], to: [0, .7, .9], aside: .2, down: [.21, .045], away: 1.55, words: 0.46 }, // the key
	{ from: [0, 13.5, 13.5], to: [0, 1.3, .4], aside: .21, down: [.25, .03], away: 1.6, words: 0.31 }, // the tape inside it
	{ from: [0, 3.2, 14], to: [0, 1.35, 0], aside: 0, down: [.08, .1], away: 2.35, words: 0.28 }, // cutting
	{ from: [0, 3.6, 17], to: [0, 2.9, 0], aside: .24, down: [.2, .02], away: 1.12, words: 0.34 }, // the link
	{ from: [-3, 4.8, 21.5], to: [.9, 2.2, -1], aside: .25, down: [.15, .02], away: 1.45, words: 0.36 }, // the window
	{ from: [0, 5, 23.5], to: [0, 2.1, 0], aside: .235, down: [.27, .02], away: 1.42, words: 0.48 }, // memory, seen straight so that heights can be compared
	{ from: [0, 9.2, 14.8], to: [0, .7, .9], aside: .2, down: [.13, .045], away: 1.6, words: 0.36 }, // the key again
];
const LAST = VIEWS.length - 1;
// How far each thing is from its place: 0 is there, -1 waits below, 1 has left through the top.
const away = (p, from, to = from) => p < from ? -ease(from - p) : p > to ? ease(p - to) : 0;

// The clip on the straight tape: pictures 14 to 22, and the boring ones in the middle.
const FIRST = 14, END = 22, CUT = [18, 20], GAP = (CUT[1] - CUT[0] + 1) * PITCH;
const X = new Vector3(1, 0, 0);
let cut = 0, fed = 0;
const lines = {
	wound(s, k, u, point, up) {
		up.set(0, 1, 0);
		tape.read(s, point).applyMatrix4(turn);
		return 1;
	},
	straight(s, k, u, point, up) {
		up.set(0, 1, 0);
		const x = (18.5 - k - u) * PITCH, gone = k >= CUT[0] && k <= CUT[1], close = part(cut, .5, .85) * GAP / 2;
		if (gone) {
			// Falls, turning around its own middle.
			const t = clamp((cut - .12 - (k - CUT[0]) * .07) / .5), angle = t * (k - 19.3) * 1.3, middle = (18 - k) * PITCH;
			point.set(middle + (x - middle) * cos(angle), 1.35 - t * t * 11 + (x - middle) * sin(angle), t * 2.4);
			up.set(-sin(angle), cos(angle), 0).applyAxisAngle(X, t * 2.2);
			return t < 1 ? 1 : 0;
		}
		const left = k > CUT[1];
		point.set(x + (left ? close : -close) + (k < FIRST ? 5 : k > END ? -5 : 0), 1.35, 0);
		return 1;
	},
	sent(s, k, u, point, up) {
		up.set(0, 1, 0);
		const inside = k >= FIRST && k <= END && !(k >= CUT[0] && k <= CUT[1]);
		const c = ((k > CUT[1] ? k - 3 : k) + u - FIRST) * PITCH - fed;
		const far = max(0, c);
		point.set(inside ? .2 - far * .66 : -14, 2.7 + (inside ? sin(far * .55) * .3 : 9), -.4 - far * .75);
		return inside ? 1 : 0;
	},
	nowhere(s, k, u, point, up) {
		up.set(0, 1, 0);
		point.set(-14 - k * .2 - u * .2, 12, 0);
		return 0;
	},
};
const LINES = [lines.wound, lines.wound, lines.straight, lines.sent, lines.nowhere, lines.nowhere, lines.wound];

let rolled = 0, pushed = 0, push = 0, rush = 0, chosen = 'petrol';
const pointer = new Vector2(), look = new Vector2(), second = new Vector3(), up2 = new Vector3();
function pose(y, time, dt) {
	let [p, inside] = place(y);
	if (calm.matches) p = Math.round(p), inside = inside.map((_, i) => i <= p ? 1 : 0);
	const pick = name => between(p, VIEWS.map(v => [v[name]].flat()));
	const [side] = pick('aside'), [low, lift] = pick('down'), [back] = pick('away'), [room] = between(p, lower), to = pick('to'), from = pick('from');
	const far = tall ? back * (1 + room * 1.5) * clamp(.56 / camera.aspect, .85, 1.5) : clamp(1.6 / camera.aspect, 1, 1.5);
	camera.position.set(to[0] + (from[0] - to[0]) * far, to[1] + (from[1] - to[1]) * far, to[2] + (from[2] - to[2]) * far);
	camera.lookAt(...to);
	camera.setViewOffset(width, height, tall ? 0 : -side * width, -(tall ? low + room * .75 : lift) * height, width, height);

	// The key opens and shows where the seconds are kept.
	const start = p < 3, open = part(inside[1], .04, .5) * (start ? 1 - part(p, 1, 1.7) : 0), keyAt = start ? away(p, 0, 1) : away(p, LAST);
	key.position.y = keyAt * 15;
	key.rotation.set(look.y * .06, (start ? -.1 + ease(p) * .5 + inside[1] * .75 : -.1) + look.x * .16, 0);
	key.visible = abs(keyAt) < 1;
	key.updateMatrix();
	cap.position.set(open * .9, CAP_UP - push * .5 + open * 2.5, -open * 1.9);
	cap.rotation.set(-open * .5, open * .5, open * .16);
	spool.rotation.y = -rolled;

	// The tape: in the key, straight for cutting, and into the phone.
	const idle = p < 1 || p > LAST - 1;
	if (idle) rolled += dt * (.35 + rush);
	const even = Math.ceil(rolled / (ALL * PITCH)) * ALL * PITCH;
	cut = p > 2 ? 1 : inside[2];
	fed = mix(-.6, 6.4 * PITCH, inside[3]);
	turn.copy(key.matrix);
	const i = min(LAST - 1, floor(p)), one = LINES[i], two = LINES[i + 1], t = p - i;
	lay(idle ? rolled : mix(rolled, even, ease(p - 1)), (s, k, u, point, up) => {
		const wide = one(s, k, u, point, up);
		if (!t || one === two) return wide;
		const m = ease(t * 1.5 - (k + u) / COUNT * .5), wide2 = two(s, k, u, second, up2);
		point.lerp(second, m);
		up.lerp(up2, m).normalize();
		return mix(wide, wide2, m);
	});
	filmMesh.visible = p < 4 || p > LAST - 1;

	const grab = (p <= 2 ? part(inside[2], .55, .95) : 1 - part(p, 2, 2.4));
	const ends = 4.5 * PITCH - part(cut, .5, .85) * GAP / 2;
	grips.forEach((grip, n) => {
		grip.visible = grab > .001 && p > 1;
		grip.position.set((n ? 1 : -1) * (ends + .1 + (1 - grab) * 5), 1.35, .02);
	});

	const phoneAt = away(p, 3);
	phone.visible = abs(phoneAt) < 1;
	phone.position.set(0, 2.95 + phoneAt * 11, 0);
	phone.rotation.set(-.04 + look.y * .05, -.42 + inside[3] * .5 + look.x * .18 + phoneAt * .8, 0);
	const wanted = phone.visible && !calm.matches;
	if (wanted && clip.paused) clip.play().catch(() => {});
	if (!wanted && !clip.paused) clip.pause();

	if (p > 2.6) openWindows();
	const shown = away(p, 4), first = THEMES.indexOf(chosen);
	windows.forEach((one, n) => {
		const slot = (n - first + 5) % 5, d = 1 - Math.exp(-dt * 7);
		one.at = calm.matches ? slot : mix(one.at, slot, d);
		const spread = mix(.35, 1, inside[4]);
		one.visible = abs(shown) < 1;
		one.position.set(one.at * 1.05 * spread, 2.35 + one.at * .34 * spread + shown * (11 + one.at) + sin(clamp(abs(one.at - slot)) * PI) * .5, -one.at * 1.5 * spread);
		one.rotation.set(0, -.3 + inside[4] * .22 + look.x * .08 + shown * .5, 0);
	});

	const memory = away(p, 5);
	towers.forEach((tower, n) => {
		tower.visible = abs(memory) < 1;
		tower.position.y = memory * 10;
		tower.scale.y = mix(.04, 1, part(inside[5] + (p > 5 ? 1 : 0), n * .1, .55 + n * .13));
		tower.rotation.y = -.3 + look.x * .15;
	});
}

/* ---------- Time ---------- */

let running = false, before = 0, seen = scrollY, slowness = 0;
function frame(now) {
	const dt = min(.05, (now - before) / 1000 || 0), slow = 1 - Math.exp(-dt * 9);
	before = now;
	seen = calm.matches ? scrollY : mix(seen, scrollY, slow);
	look.lerp(pointer, 1 - Math.exp(-dt * 4));
	push = calm.matches ? pushed : mix(push, pushed, 1 - Math.exp(-dt * 28));
	rush *= Math.exp(-dt * 2.2);
	pose(seen, now / 1000, calm.matches ? 0 : dt);
	renderer.render(scene, camera);
	// Under 25 frames a second for a while: draw fewer points. Phones that save power stay at 30 and keep the sharp picture.
	slowness = clamp(slowness + (dt > .04 ? 1 : -1), 0, 60);
	if (slowness === 60 && renderer.getPixelRatio() > .8) {
		renderer.setPixelRatio(renderer.getPixelRatio() * .8);
		slowness = 0;
	}
	running = !document.hidden && !calm.matches;
	if (running) requestAnimationFrame(frame);
}
function awake() {
	if (running || document.hidden) return;
	running = true;
	requestAnimationFrame(frame);
}
document.addEventListener('visibilitychange', awake);
addEventListener('scroll', awake, { passive: true });
addEventListener('pointermove', e => { if (e.pointerType === 'mouse') pointer.set(e.clientX / innerWidth * 2 - 1, e.clientY / innerHeight * 2 - 1); }, { passive: true });
// A phone hides its address bar while scrolling, which must not make the picture jump.
let lastWidth = 0;
new ResizeObserver(() => { if (canvas.clientWidth !== lastWidth || abs(canvas.clientHeight - height) > 120) { lastWidth = canvas.clientWidth; measure(); } }).observe(canvas);
new ResizeObserver(measure).observe(document.body);

/* ---------- Pressing the key ---------- */

const ray = new Raycaster(), spot = new Vector2();
const over = e => {
	spot.set(e.clientX / width * 2 - 1, 1 - e.clientY / height * 2);
	ray.setFromCamera(spot, camera);
	return key.visible && ray.intersectObject(capMesh).length > 0;
};
document.addEventListener('theme', e => { chosen = e.detail; awake(); });
document.addEventListener('save', () => {
	pushed = 1;
	rush = 16;
	setTimeout(() => { pushed = 0; awake(); }, 150);
	awake();
});
const story = document.querySelector('main');
story.addEventListener('pointermove', e => { root.classList.toggle('over', !e.target.closest('a, button, label') && over(e)); });
story.addEventListener('click', e => { if (!e.target.closest('a, button, label') && over(e)) document.getElementById('save').click(); });

document.fonts.load('700 100px Archivo').then(letters, letters).then(measure);
document.getElementById('language').addEventListener('click', measure); // the words change their height
letters();
measure();
