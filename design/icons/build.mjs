// Regenerate with node design/icons/build.mjs from the repository root.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { compile } from '@tailwindcss/node';
import { createJiti } from 'jiti';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const load = createJiti(import.meta.url, {
    alias: { '@': resolve('resources/js') },
    jsx: { runtime: 'automatic' },
    fsCache: false,
});
const { glyph, ...icons } = load('@/components/icons/index.tsx');
const { ProviderChip, RuntimeChip } = load('@/components/icons/Chips.tsx');
const { EmptyArt, HealthFieldArt } = load('@/components/illustrations/index.tsx');
const names = Object.keys(icons).sort();
const scenes = [
    'keys', 'servers', 'sites', 'deploys', 'agents', 'notifications', 'search',
    'diary', 'environment', 'metrics', 'not-found', 'server-error', 'login',
];
const providers = ['digitalocean', 'hetzner', 'aws', 'custom'];
const runtimes = ['rust', 'go', 'php'];

function pair(title, render) {
    return `<figure><figcaption>${title}</figcaption>${['dark', 'light'].map(theme =>
        `<div data-theme="${theme}">${renderToStaticMarkup(render(), { identifierPrefix: theme })}</div>`
    ).join('')}</figure>`;
}

const gallery = `
<section id="icons">
<h2>Glyphs <small>${names.length} exports · 16 &amp; 24 px</small></h2>
<div class="gallery">
${names.map(name => pair(name, () => [16, 24].map(size => createElement(icons[name], { size, key: size })))).join('\n')}
</div></section>
<section id="chips">
<h2>Providers &amp; runtimes <small>16 px</small></h2>
<div class="gallery">
${providers.map(provider => pair(provider, () => createElement(ProviderChip, { provider, label: true }))).join('\n')}
${runtimes.map(runtime => pair(runtime, () => createElement(RuntimeChip, { runtime }))).join('\n')}
</div></section>
<section id="art">
<h2>Illustrations <small>120 × 48 px · login 240 × 160 px</small></h2>
<div class="gallery">
${scenes.map(name => pair(name, () => name === 'login' ? createElement(HealthFieldArt) : createElement(EmptyArt, { name }))).join('\n')}
</div></section>`;

// Resolve theme variables inside each sample so both palettes can share one page.
const css = readFileSync('resources/css/app.css', 'utf8');
const tokens = css.slice(css.indexOf('@theme {'), css.indexOf('/* Keyframes the component')).replace('@theme {', '@theme inline {');
const palettes = css.slice(css.indexOf(':root,'), css.indexOf('@utility focus-inset'));
const compiler = await compile(`@import 'tailwindcss';\n${tokens}\n${palettes}`, {
    base: process.cwd(),
    onDependency() {},
});
const classes = new Set(Array.from(gallery.matchAll(/class="([^"]*)"/g)).flatMap(match => match[1].split(' ')));
const utilities = compiler.build([...classes]);
function font(pkg, family) {
    const dir = 'node_modules/@fontsource-variable/' + pkg;
    const data = readFileSync(`${dir}/files/${pkg}-latin-wght-normal.woff2`, 'base64');
    return `/* ${readFileSync(dir + '/LICENSE', 'utf8')} */
    @font-face {font-family:"${family}";font-weight:100 900;src:url(data:font/woff2;base64,${data}) format("woff2")}`;
}

const html = `<!doctype html>
<!-- Generated from the Sokmo components with node design/icons/build.mjs -->
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sokmo · Icon reference</title>
<style>
${font('geist','Geist Variable')}
${font('geist-mono','Geist Mono Variable')}
${utilities}
body {background:var(--s-canvas);color:var(--s-fg);font:14px/1.5 "Geist Variable",sans-serif}
main,nav {width:min(1440px,94%);margin:auto}
header {position:sticky;top:0;background:var(--s-panel);border-bottom:1px solid var(--s-line);z-index:1}
nav,h1,h2 {display:flex;align-items:center;gap:20px}
nav {flex-wrap:wrap;padding:14px 0;gap:12px 20px}
h1 {gap:10px;margin-right:auto;font-size:17px;letter-spacing:-.03em;font-weight:600}
h1 svg {fill:var(--s-brand-mark)}
a,small,figcaption {font:12px "Geist Mono Variable",monospace;color:var(--s-fg-2)}
a:hover,a:focus {color:var(--s-accent-fg)}
input {background:var(--s-inset);border:1px solid var(--s-line-strong);border-radius:6px;padding:6px 10px;width:190px;font-size:13px}
input:focus {outline:2px solid var(--s-accent-fg)}
section {scroll-margin-top:90px;margin:32px auto 48px}
h2 {font-size:18px;font-weight:550;margin-bottom:14px;gap:14px;letter-spacing:-.02em}
small {color:var(--s-fg-muted);letter-spacing:0}
.gallery {display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,216px),1fr));gap:12px}
figure {border:1px solid var(--s-line);border-radius:8px;background:var(--s-panel);display:grid;grid-template-columns:1fr 1fr;overflow:hidden;break-inside:avoid}
figure:hover {border-color:var(--s-accent-fg)}
figcaption {grid-column:1/-1;border-bottom:1px solid var(--s-line);padding:10px 12px}
figure>div {display:flex;align-items:center;justify-content:center;background:var(--s-panel);color:var(--s-fg-2);gap:20px;min-height:68px}
#art .gallery {grid-template-columns:repeat(auto-fill,minmax(min(100%,508px),1fr))}
#art figure>div {padding:12px 0}
#art svg {max-width:240px}
#chips .gallery {grid-template-columns:repeat(auto-fill,minmax(min(100%,260px),1fr))}
#chips figure>div {font-size:12px}
[hidden] {display:none}
@media(max-width:560px) {nav {gap:10px}input {width:100%}#art figure {grid-template-columns:1fr}section {scroll-margin-top:118px}}
@media print {header {position:static}input {display:none}body {print-color-adjust:exact}}
</style>
<header><nav>
<h1><svg width="26" height="26" viewBox="0 0 48 48" aria-hidden="true"><path d="M11 21A18 18 0 0 1 47 21ZM1 27H37A18 18 0 0 1 1 27Z"/></svg>Sokmo</h1>
<a href="#icons">Glyphs</a><a href="#chips">Chips</a><a href="#art">Illustrations</a>
<input type="search" placeholder="Filter by name" aria-label="Filter by name">
</nav></header>
<main>${gallery}<p role="status" hidden>No matches</p></main>
<script>
const filter = document.querySelector('input');
filter.addEventListener('input', () => {
    const term = filter.value.toLowerCase().trim();
    for (const figure of document.querySelectorAll('figure')) {
        figure.hidden = !figure.textContent.toLowerCase().includes(term);
    }
    for (const section of document.querySelectorAll('section')) {
        section.hidden = !section.querySelector('figure:not([hidden])');
    }
    document.querySelector('[role=status]').hidden = !!document.querySelector('section:not([hidden])');
});
</script>
</html>`;
writeFileSync(new URL('./sheet.html', import.meta.url), html);
