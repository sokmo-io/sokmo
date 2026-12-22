import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import { domainFrom } from '@/lib/validate';
import { checkUserName, SiteUser, suggestUser } from './SiteUser';

const sites = [{ id: 'abc', name: 'Shop', domain: 'shop.test', user: 'store' }];
const reserved = ['root', 'postgres', 'admin'];

it('checks the same names and suggests a valid first label with space for the suffix', () => {
    for (const name of [
        'root',
        'postgres',
        'systemd-unit',
        'site_8',
        'pg_monitor',
        'ab',
        'Aaa',
        '1abc',
        '-abc',
        'abc#',
        'a'.repeat(33),
    ]) {
        expect(checkUserName(name, [], reserved)).toBeTruthy();
    }
    expect(checkUserName('abc', ['abc'], reserved)).toBeTruthy();
    expect(checkUserName('a_1-2', [], reserved)).toBeUndefined();
    expect(suggestUser('app.159-1-2-3.sslip.io', [], reserved)).toBe('app');
    expect(suggestUser('159-1-2-3.sslip.io', [], reserved)).toBe('app');
    expect(domainFrom('bücher.example')).toBe('xn--bcher-kva.example');
    expect(suggestUser('bücher.example', [], reserved)).toBe('xn--bcher-kva');
    expect(suggestUser('admin.test', [], reserved)).toBe('admin2');
    expect(suggestUser('a'.repeat(50) + '.test', ['a'.repeat(32)], reserved)).toBe('a'.repeat(31) + '2');
});

it('shows the name field on change and a warning only for a shared user', () => {
    const custom = render(<SiteUser name="store" error="Taken" shareWith={null} sites={sites} change={vi.fn()} />);
    expect(custom).toContain('Create a new user');
    expect(custom).toContain('Use the same user as another site');
    expect(custom).toContain('value="store"');
    expect(custom).not.toContain('Both sites');
    const shared = render(<SiteUser name={null} shareWith="abc" sites={sites} change={vi.fn()} />);
    expect(shared).toMatch(/Shop<span[^>]*> · shop\.test · store</);
    expect(shared).toContain(
        'SSH access given to this user works for both, and anyone with access can change either site&#x27;s code.',
    );
    expect(shared).not.toContain('User name');
});
