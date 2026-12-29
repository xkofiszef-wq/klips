// The home page: two languages, five sets of colours, and a small Klips that works on the video.
const $ = id => document.getElementById(id);
let polish = (localStorage.language ?? navigator.language).startsWith('pl');
const english = new Map([...document.querySelectorAll('[data-pl]')].map(e => [e, e.innerHTML]));

function speak() {
	document.documentElement.lang = polish ? 'pl' : 'en';
	for (const [e, words] of english) e.innerHTML = polish ? e.dataset.pl : words;
	Object.assign($('language'), { textContent: polish ? 'English' : 'Polski', lang: polish ? 'en' : 'pl' });
}
$('language').hidden = false;
$('language').onclick = () => { polish = !polish; localStorage.language = polish ? 'pl' : 'en'; speak(); label(); };
$('host').textContent = location.host;

document.querySelector('fieldset').onchange = ({ target }) => {
	document.documentElement.dataset.theme = target.value;
	$('library').src = `/${target.value}.webp`;
};
// The browser may remember the choice after a reload.
document.querySelector('[name=theme]:checked').dispatchEvent(new Event('change', { bubbles: true }));

// The strip holds the last seconds. The oldest picture falls off, exactly like in Klips.
const video = document.querySelector('video'), strip = $('strip'), pen = strip.getContext('2d'), stage = strip.parentElement;
const CELL = 120, STEP = .6, KEPT = STEP * strip.width / CELL;
let last = 0, clip;

function look() {
	const now = video.currentTime;
	if (clip) {
		if (now >= clip.to || now < clip.from - .3) video.currentTime = clip.from;
	} else if (now < last || now - last >= STEP) {
		if (now < last) pen.clearRect(0, 0, strip.width, strip.height);
		pen.drawImage(strip, -CELL, 0);
		pen.drawImage(video, strip.width - CELL, 0, CELL, strip.height);
		last = now;
	}
	requestAnimationFrame(look);
}
function label() {
	$('save').firstChild.textContent = clip ? (polish ? 'Wróć do gry' : 'Back to the game') : english.get($('save').firstChild) && (polish ? $('save').firstChild.dataset.pl : english.get($('save').firstChild));
	const long = clip && Math.round(clip.to - clip.from);
	if (clip) $('saved').textContent = polish ? `Zapisane: ostatnie ${long} s` : `Saved: the last ${long} s`;
}
function save() {
	if (clip) {
		video.currentTime = last = clip.to;
		clip = undefined;
	} else {
		const to = Math.max(video.currentTime, 1);
		clip = { from: Math.max(0, to - KEPT), to };
		video.currentTime = clip.from;
	}
	stage.classList.toggle('caught', !!clip);
	label();
	video.play();
}
$('save').hidden = false;
$('save').onclick = save;
addEventListener('keydown', e => { if (e.key === 'F8' && !e.repeat) { e.preventDefault(); save(); } });
if (!matchMedia('(prefers-reduced-motion: reduce)').matches) video.play().catch(() => {});
look();
speak();
label();
