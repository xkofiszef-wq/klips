// Signs the klips.exe from build.ps1, so every installed Klips takes it from the newest release on GitHub.
//   node installer/publish.js               writes target/release-<version>/latest.txt, then:
//   gh release create v<version> target/release-<version>/* --title "Klips <version>" --notes-file <notes>
//   node installer/publish.js --new-key     once: makes the key and shows its public half for src/update.rs
// The key stays outside this folder. Without it no installed Klips accepts a new version, so keep a copy of it.
const crypto = require('crypto'), fs = require('fs'), os = require('os'), path = require('path');
const { KLIPS_KEY_FILE, KLIPS_VERSION, KLIPS_OUT } = process.env; // For trials.
const file = KLIPS_KEY_FILE ?? path.join(os.homedir(), '.klips', 'update.key');
const half = key => { const { x, y } = key.export({ format: 'jwk' }); return Buffer.concat([x, y].map(n => Buffer.from(n, 'base64url'))).toString('hex'); };

if (process.argv[2] === '--new-key') {
	const { privateKey, publicKey } = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' });
	fs.mkdirSync(path.dirname(file), { recursive: true });
	fs.writeFileSync(file, privateKey.export({ type: 'pkcs8', format: 'pem' }), { flag: 'wx', mode: 0o600 });
	console.log(half(publicKey));
	process.exit();
}
const root = path.join(__dirname, '..'), read = (...name) => fs.readFileSync(path.join(root, ...name), 'utf8');
const version = KLIPS_VERSION ?? /^version = "(\d+\.\d+\.\d+)"/m.exec(read('Cargo.toml'))[1];
const out = KLIPS_OUT ?? path.join(root, 'target', `release-${version}`);
const key = crypto.createPrivateKey(fs.readFileSync(file));
if (!KLIPS_KEY_FILE && !read('src', 'update.rs').includes(half(crypto.createPublicKey(key)))) throw new Error('This is not the key from src/update.rs.');
const hash = crypto.createHash('sha256').update(fs.readFileSync(path.join(out, `klips-${version}.exe`))).digest('hex');
const text = `klips ${version} ${hash}`;
fs.writeFileSync(path.join(out, 'latest.txt'), `${text} ${crypto.sign('sha256', text, { key, dsaEncoding: 'ieee-p1363' }).toString('hex')}\n`);
console.log(`${version} is signed`);
