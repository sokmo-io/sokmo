import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import { DemoLine } from './DemoLine';

it('says that this is a demo, and how to get a Sokmo of your own', () => {
    const html = renderToStaticMarkup(<DemoLine />);
    expect(html).toContain('This is a demo.');
    expect(html).toMatch(/<a href="https:\/\/sokmo\.io\/get-started"[^>]*>Install Sokmo/);
});
