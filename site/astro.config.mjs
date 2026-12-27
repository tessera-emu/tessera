// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

const site = 'https://tessera-emu.github.io';
const github = 'https://github.com/tessera-emu/tessera';

// https://astro.build/config
export default defineConfig({
	site,
	base: '/tessera/',
	// The pictures and the icon are the repository's own, beside this folder.
	vite: { server: { fs: { allow: ['..'] } } },
	integrations: [
		starlight({
			title: 'Tessera',
			description: 'One app for the games of many consoles: Game Boy, Game Boy Color and PlayStation, on Windows, macOS, Linux and Android.',
			logo: { src: '../assets/icons/tessera.svg', alt: '' },
			favicon: '/favicon.svg',
			customCss: ['./src/styles/tessera.css'],
			social: [
				{ icon: 'github', label: 'GitHub', href: github },
				{ icon: 'patreon', label: 'Patreon', href: 'https://www.patreon.com/packetthrower' },
			],
			head: [
				{ tag: 'meta', attrs: { property: 'og:image', content: `${site}/tessera/preview.png` } },
				{ tag: 'meta', attrs: { name: 'twitter:image', content: `${site}/tessera/preview.png` } },
			],
			components: { Hero: './src/components/Hero.astro' },
			sidebar: [
				{ label: 'Start here', items: ['install', 'getting-started', 'controls'] },
				{
					label: 'Systems',
					items: [
						{ label: 'Roadmap', slug: 'roadmap' },
						{
							label: 'Game Boy',
							items: [
								{ label: 'Overview', slug: 'game-boy' },
								{ label: 'Games checked', slug: 'game-boy/games' },
								{ label: 'Accuracy tests', slug: 'game-boy/tests' },
								{ label: 'Options and details', slug: 'game-boy/details' },
							],
						},
						{
							label: 'PlayStation',
							items: [
								{ label: 'Overview', slug: 'playstation' },
								{ label: 'Games checked', slug: 'playstation/games' },
								{ label: 'Accuracy tests', slug: 'playstation/tests' },
								{ label: 'Options and details', slug: 'playstation/details' },
							],
						},
						{
							label: 'NES and Famicom',
							items: [
								{ label: 'Overview', slug: 'nes' },
								{ label: 'Accuracy tests', slug: 'nes/tests' },
								{ label: 'Options and details', slug: 'nes/details' },
							],
						},
					],
				},
				{ label: 'Guides', items: [{ label: 'Saves and RetroArch', slug: 'saves' }, 'files', 'skins', 'requirements', 'troubleshooting'] },
				{
					label: 'Project',
					items: [
						'changelog',
						{ label: 'Report a problem', link: `${github}/issues` },
					],
				},
			],
		}),
	],
});
