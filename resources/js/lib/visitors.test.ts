import { expect, it } from 'vite-plus/test';

import { wiresBetween } from '@/components/visitors/wires';

import { asDraft, asWish, errorsOf, fullAddress, isChanged, isWhole, logoSource } from './visitors';

const page = { title: 'We open soon', text: 'Almost ready.', logo: null };

it('sends only what belongs to the chosen answer', () => {
    const all = { site: 'a', to: 'www.example.com', page };
    expect(asWish({ ...all, answer: 'site' })).toEqual({ answer: 'site', site: 'a' });
    expect(asWish({ ...all, answer: 'send' })).toEqual({ answer: 'send', to: 'https://www.example.com' });
    expect(asWish({ ...all, answer: 'nothing' })).toEqual({ answer: 'nothing' });
    expect(asWish({ ...all, answer: 'page' })).toEqual({ answer: 'page', ...page });
    expect(asWish({ ...all, answer: 'page', page: null })).toEqual({ answer: 'page' });
});

it('adds https:// only where nobody typed another beginning', () => {
    expect(fullAddress(' www.example.com ')).toBe('https://www.example.com');
    expect(fullAddress('http://www.example.com')).toBe('http://www.example.com');
    expect(fullAddress('ftp://www.example.com')).toBe('ftp://www.example.com');
    expect(fullAddress(' ')).toBe('');
});

it('knows what is new and what is missing', () => {
    const saved = { answer: 'send', waiting: false, site: null, to: 'https://www.example.com', page: null } as const;
    const draft = asDraft(saved);
    expect(draft.to).toBe('www.example.com');
    expect(isChanged(draft, saved)).toBe(false);
    expect(isChanged({ ...draft, site: 'a' }, saved)).toBe(false);
    expect(isChanged({ ...draft, answer: 'nothing' }, saved)).toBe(true);
    // A server where nobody chose: the first answer counts, and none does not.
    expect(isChanged(asDraft(null), null)).toBe(false);
    expect(isChanged({ ...asDraft(null), answer: 'page' }, null)).toBe(true);

    expect(isWhole({ ...draft, to: ' ' })).toBe(false);
    expect(isWhole({ ...draft, answer: 'site' })).toBe(false);
    expect(isWhole({ ...draft, answer: 'site', site: 'a' })).toBe(true);
    expect(isWhole(asDraft(null))).toBe(false);
});

it('finds the errors and the logo of one question', () => {
    expect(errorsOf({ 'domain.to': 'No.', 'address.to': 'Not here.', visitors: 'Nothing changed.' }, 'domain')).toEqual(
        {
            to: 'No.',
        },
    );
    expect(logoSource('s1', '0123456789abcdef')).toBe('/servers/s1/visitors/logos/0123456789abcdef.png');
    expect(logoSource('s1', 'iVBORw0KGgoAAAANSUhEUg')).toBe('data:image/png;base64,iVBORw0KGgoAAAANSUhEUg');
});

it('draws the lines to answers below, beside and further in', () => {
    const box = (left: number, top: number, width: number, height: number) => ({
        left,
        top,
        right: left + width,
        bottom: top + height,
    });
    const below = wiresBetween(box(0, 0, 400, 100), [box(0, 132, 90, 80), box(100, 132, 90, 80)]);
    expect(below.map(({ end }) => end)).toEqual([
        [45, 132],
        [145, 132],
    ]);
    const beside = wiresBetween(box(0, 0, 200, 100), [box(236, 0, 200, 60), box(236, 70, 200, 60)]);
    expect(beside.map(({ end }) => end)).toEqual([
        [236, 30],
        [236, 100],
    ]);
    const inside = wiresBetween(box(0, 0, 300, 100), [box(28, 114, 272, 60), box(28, 182, 272, 60)]);
    expect(inside.map(({ d }) => d)).toEqual(['M13 100V136Q13 144 21 144H28', 'M13 100V204Q13 212 21 212H28']);
});
