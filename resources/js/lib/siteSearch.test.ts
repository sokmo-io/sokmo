import { expect, it } from 'vite-plus/test';

import { searchSites } from './siteSearch';

const sites = [
    { name: 'blog', domain: 'shop-news.example.com' },
    { name: 'my-shop', domain: 'my.example.com' },
    { name: 'shop-api', domain: 'api.example.com' },
    { name: 'docs', domain: 'docs.example.com' },
];
const names = (query: string) => searchSites(sites, query).map((site) => site.name);

it('puts names that start with the words first, then names, then domains', () => {
    expect(names('Shop')).toEqual(['shop-api', 'my-shop', 'blog']);
    expect(names('api shop')).toEqual(['shop-api']);
    expect(names('docs example')).toEqual(['docs']);
    expect(names('invoice')).toEqual([]);
    expect(names(' ')).toEqual(['blog', 'my-shop', 'shop-api', 'docs']);
});
