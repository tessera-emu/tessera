// Writes the site's pages from the repository's own documents, so there's one
// copy of each. Runs before every build and dev start. A document needs only
// a line in PAGES, and one in astro.config.mjs's sidebar.
//
// A link to a document with a page here goes to that page; any other file in
// the repository is linked on GitHub. tools/check-docs.py has already checked
// that they all lead somewhere.
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { released } from '../released.mjs';

const site = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const root = resolve(site, '..');
const out = join(site, 'src/content/docs');
const base = '/tessera/';
const github = 'https://github.com/tessera-emu/tessera';

/** Repository file → page. */
const PAGES = {
	'docs/guide/install.md': 'install',
	'docs/guide/getting-started.md': 'getting-started',
	'docs/guide/controls.md': 'controls',
	'docs/guide/saves.md': 'saves',
	'docs/guide/moving.md': 'moving',
	'docs/guide/files.md': 'files',
	'docs/guide/skins.md': 'skins',
	'docs/guide/troubleshooting.md': 'troubleshooting',
	'docs/guide/requirements.md': 'requirements',
	'docs/guide/roadmap.md': 'roadmap',
	'docs/guide/game-boy.md': 'game-boy',
	'docs/systems/gb/compatibility.md': 'game-boy/games',
	'docs/systems/gb/test-roms.md': 'game-boy/tests',
	'docs/systems/gb/README.md': 'game-boy/details',
	'docs/guide/playstation.md': 'playstation',
	'docs/systems/psx/compatibility.md': 'playstation/games',
	'docs/systems/psx/test-roms.md': 'playstation/tests',
	'docs/systems/psx/README.md': 'playstation/details',
	'docs/guide/nes.md': 'nes',
	'docs/systems/nes/test-roms.md': 'nes/tests',
	'docs/systems/nes/README.md': 'nes/details',
	'docs/guide/game-boy-advance.md': 'game-boy-advance',
	'docs/systems/gba/compatibility.md': 'game-boy-advance/games',
	'docs/systems/gba/test-roms.md': 'game-boy-advance/tests',
	'docs/systems/gba/README.md': 'game-boy-advance/details',
	'docs/guide/super-nintendo.md': 'super-nintendo',
	'docs/systems/snes/compatibility.md': 'super-nintendo/games',
	'docs/systems/snes/test-roms.md': 'super-nintendo/tests',
	'docs/systems/snes/README.md': 'super-nintendo/details',
	'docs/guide/genesis.md': 'genesis',
	'docs/systems/megadrive/compatibility.md': 'genesis/games',
	'docs/systems/megadrive/test-roms.md': 'genesis/tests',
	'docs/systems/megadrive/README.md': 'genesis/details',
	'docs/guide/sega-cd.md': 'sega-cd',
	'docs/guide/32x.md': '32x',
	'docs/guide/master-system.md': 'master-system',
	'docs/systems/mastersystem/compatibility.md': 'master-system/games',
	'docs/systems/mastersystem/README.md': 'master-system/details',
	'docs/guide/sg-1000.md': 'sg-1000',
	'docs/guide/turbografx.md': 'turbografx',
	'docs/systems/pcengine/compatibility.md': 'turbografx/games',
	'docs/systems/pcengine/README.md': 'turbografx/details',
	'docs/guide/neo-geo.md': 'neo-geo',
	'docs/systems/neogeo/compatibility.md': 'neo-geo/games',
	'docs/systems/neogeo/README.md': 'neo-geo/details',
	'CHANGELOG.md': 'changelog',
};
/** Pages whose own title says too little away from its folder. */
const TITLES = { 'game-boy/details': 'Game Boy: options and details', 'playstation/details': 'PlayStation: options and details', 'nes/details': 'NES: options and details', 'game-boy-advance/details': 'Game Boy Advance: options and details', 'super-nintendo/details': 'Super Nintendo: options and details', 'genesis/details': 'Genesis: options and details', 'master-system/details': 'Master System: options and details', 'turbografx/details': 'TurboGrafx-16: options and details', 'neo-geo/details': 'Neo Geo: options and details' };

for (const name of readdirSync(out)) if (name !== 'index.mdx') rmSync(join(out, name), { recursive: true });

for (const [file, page] of Object.entries(PAGES)) {
	const from = join(root, file);
	const to = join(out, `${page}.md`);
	const [, heading, rest] = readFileSync(from, 'utf8').match(/^# (.+)\n+([\s\S]*)$/);
	const link = (all, bang, text, target) => {
		if (/^([a-z]+:|#)/.test(target)) return all;
		const [path, anchor] = target.split('#');
		const real = resolve(dirname(from), decodeURI(path));
		if (!existsSync(real)) throw new Error(`${file}: nothing at ${target}`);
		if (bang) return `![${text}](${relative(dirname(to), real)})`;
		const inRepo = relative(root, real);
		const hash = anchor ? `#${anchor}` : '';
		return PAGES[inRepo] ? `[${text}](${base}${PAGES[inRepo]}/${hash})` : `[${text}](${github}/blob/main/${inRepo}${hash})`;
	};
	const body = rest.replace(/(!?)\[([^\]]*)\]\(([^)\s]+)\)/g, link);
	// The first paragraph, as plain text, for search engines and previews.
	const description = rest.split('\n\n')[0].replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/[`*]/g, '').replace(/\s+/g, ' ').trim();
	const soon = page === 'install' && !released ? ':::note[Coming soon]\nThe first release is on its way. The downloads below will be here when it is out.\n:::\n\n' : '';
	const front = { title: TITLES[page] ?? heading, description, editUrl: `${github}/edit/main/${file}` };
	mkdirSync(dirname(to), { recursive: true });
	writeFileSync(to, `---\n${Object.entries(front).map(([k, v]) => `${k}: ${JSON.stringify(v)}`).join('\n')}\n---\n\n${soon}${body}`);
}

mkdirSync(join(site, 'public'), { recursive: true });
copyFileSync(join(root, 'assets/icons/tessera.svg'), join(site, 'public/favicon.svg'));
copyFileSync(join(root, 'docs/images/ui/01-home.png'), join(site, 'public/preview.png'));
console.log(`sync-docs: ${Object.keys(PAGES).length} pages`);
