import { expect, it } from 'vite-plus/test';

import { removedSite } from './removedSite';

it('names a restore copy still listed after the main database was deleted', () => {
    const copy = 'shop_before_20261223_040506';
    expect(removedSite('shop.example.com', { database: 'gone', names: [copy] })).toBe(
        `removed the site shop.example.com. Its database was already gone from the server. The restore copy ${copy} is listed under Kept without a site.`,
    );
});
