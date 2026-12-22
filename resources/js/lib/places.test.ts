import { expect, test } from 'vitest';

import { placeOf } from './places';

test.each([
    ['hetzner', 'fsn1-dc14', 'Falkenstein, Germany', 'de'],
    ['digitalocean', 'NYC3', 'New York, USA', 'us'],
    ['digitalocean', 'sgp1', 'Singapore', 'sg'],
    ['upcloud', 'fi-hel1', 'Helsinki, Finland', 'fi'],
    ['akamai', 'us-ord', 'Chicago, USA', 'us'],
    ['aws', 'eu-central-1a', 'Frankfurt, Germany', 'de'],
    ['google', 'europe-west3-c', 'Frankfurt, Germany', 'de'],
    // One code, two providers, two places.
    ['aws', 'ap-southeast-3', 'Jakarta, Indonesia', 'id'],
    ['alibaba', 'ap-southeast-3', 'Kuala Lumpur, Malaysia', 'my'],
])('%s calls it %s', (provider, region, name, country) => {
    expect(placeOf(provider, region)).toMatchObject({ name, country });
});

test('a place that nobody knows keeps its code and has no flag', () => {
    expect(placeOf('hetzner', 'eu-central')).toEqual({ city: 'eu-central', name: 'eu-central' });
    expect(placeOf('custom', null)).toBeNull();
});
