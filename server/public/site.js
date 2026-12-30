// The home page: two languages, the colours of every part, and the F8 key. The 3D picture itself is in scene/scene.js.
const root = document.documentElement;
const drawn = (() => { try { return !!document.createElement('canvas').getContext('webgl2'); } catch { return false; } })();
// Without 3D the page is shorter and shows plain pictures.
if (drawn) root.classList.add('alive');

document.addEventListener('DOMContentLoaded', () => {
	const $ = id => document.getElementById(id);
	if (drawn) document.head.append(Object.assign(document.createElement('script'), { src: '/scene.js' }));
	let polish = (localStorage.language ?? navigator.language).startsWith('pl');
	const english = new Map([...document.querySelectorAll('[data-pl]')].map(e => [e, e.innerHTML]));
	const say = (en, pl) => polish ? pl : en;

	function speak() {
		root.lang = polish ? 'pl' : 'en';
		for (const [e, words] of english) e.innerHTML = polish ? e.dataset.pl : words;
		Object.assign($('language'), { textContent: polish ? 'English' : 'Polski', lang: polish ? 'en' : 'pl' });
		$('saved').textContent = say('Free, for Windows 10 and 11', 'Za darmo, na Windows 10 i 11');
	}
	$('language').hidden = false;
	$('language').onclick = () => { polish = !polish; localStorage.language = polish ? 'pl' : 'en'; speak(); };
	$('host').textContent = location.host;

	const beats = [...document.querySelectorAll('[data-beat]')], theme = () => document.querySelector('[name=theme]:checked').value;
	/** The ground takes the colour of the part in the middle of the window. Words that leave fade before they reach the bar. */
	function paint() {
		const at = beats.findLast(beat => beat.getBoundingClientRect().top < innerHeight / 2) ?? beats[0];
		root.dataset.theme = at.dataset.beat === 'looks' ? theme() : at.dataset.beat;
		if (drawn) for (const beat of beats.slice(0, -1)) beat.firstElementChild.style.opacity = Math.min(1, Math.max(0, 1 - (1 - beat.getBoundingClientRect().bottom / innerHeight) * 7));
	}
	addEventListener('scroll', paint, { passive: true });
	document.querySelector('.looks').onchange = () => {
		$('library').src = `/${theme()}.webp`;
		document.dispatchEvent(new CustomEvent('theme', { detail: theme() }));
		paint();
	};
	// The browser may remember the choice after a reload.
	addEventListener('load', () => document.querySelector('.looks').onchange());

	const sound = new Audio();
	Object.assign(sound, { preload: 'none', src: '/clip.wav', volume: .5 });
	let back;
	function save() {
		document.dispatchEvent(new Event('save'));
		sound.currentTime = 0;
		sound.play().catch(() => {});
		$('saved').textContent = say('Clip saved: the last 30 seconds', 'Klip zapisany: ostatnie 30 sekund');
		clearTimeout(back);
		back = setTimeout(speak, 2600);
	}
	$('save').hidden = !drawn;
	$('save').onclick = save;
	addEventListener('keydown', e => { if (e.key === 'F8' && !e.repeat && drawn) { e.preventDefault(); save(); } });
	speak();
	paint();
});
