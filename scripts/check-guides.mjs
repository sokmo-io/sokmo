/*
 * Asks the website for every guide that the panel links to: is the page there, and the heading in it?
 *
 *   node scripts/check-guides.mjs
 *
 * Run it after a change in resources/js/lib/guides.ts, and after guides on the website got other names. It needs a
 * network, so it is not one of the checks of a pull request.
 */
import { guideHref, guides, repoDocs } from '../resources/js/lib/guides.ts';
import { hasHeading, readPage } from './guide-pages.ts';

const wanted = [...Object.keys(guides).map((name) => guideHref(name)), ...Object.values(repoDocs)];
const pages = new Map();

/** Each page is asked for once. */
function page(address) {
    if (!pages.has(address)) pages.set(address, readPage(address));
    return pages.get(address);
}

let wrong = 0;
for (const href of wanted) {
    const [address, heading] = href.split('#');
    const { html, moved, problem } = await page(address);
    // GitHub adds its headings later, in the browser. A test looks for those in the file itself.
    const here = !heading || new URL(address).host === 'github.com' || (html && hasHeading(html, heading));
    const said = problem ?? (moved ? `moved to ${moved}` : here ? null : `has no heading #${heading}`);
    if (said) wrong += 1;
    console.log(`${said ? 'WRONG' : 'ok   '} ${href}${said ? `: ${said}` : ''}`);
}
console.log(wrong ? `${wrong} of ${wanted.length} are wrong.` : `All ${wanted.length} are online.`);
process.exitCode = wrong ? 1 : 0;
