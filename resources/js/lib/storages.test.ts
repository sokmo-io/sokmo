import { expect, it } from 'vite-plus/test';

import { storageOf } from './storages';

it.each([
    ['https://sgp1.digitaloceanspaces.com', 'sgp1', 'digitalocean', 'DigitalOcean Spaces', 'Singapore'],
    ['https://abc123.eu.r2.cloudflarestorage.com', 'auto', 'cloudflare', 'Cloudflare R2', null],
    ['https://s3.eu-central-1.amazonaws.com', 'eu-central-1', 'aws', 'Amazon S3', 'Frankfurt'],
    ['https://s3.eu-central-003.backblazeb2.com', 'eu-central-003', 'backblaze', 'Backblaze B2', null],
    ['https://fsn1.your-objectstorage.com', 'fsn1', 'hetzner', 'Hetzner Object Storage', 'Falkenstein'],
    // The same code is Amsterdam there.
    ['https://s3.eu-central-1.wasabisys.com', 'eu-central-1', 'wasabi', 'Wasabi', null],
    ['https://SGP1.DigitalOceanSpaces.com./', 'sgp1', 'digitalocean', 'DigitalOcean Spaces', 'Singapore'],
    ['https://s3.example.amazonaws.com', 'constructor', 'aws', 'Amazon S3', null],
    ['https://sgp1.digitaloceanspaces.com', 'us-east-1', 'digitalocean', 'DigitalOcean Spaces', null],
])('knows %s', (endpoint, region, provider, name, place) => {
    expect(storageOf(endpoint, region)).toEqual({ provider, name, place });
});

it.each([
    'https://digitaloceanspaces.com.example.com',
    'https://notdigitaloceanspaces.com',
    'https://example.com/sgp1.digitaloceanspaces.com',
    'https://storage.example.com:9000',
])('does not take %s for a provider', (endpoint) => {
    expect(storageOf(endpoint, 'sgp1')).toEqual({ provider: null, name: new URL(endpoint).hostname, place: null });
});

it('shows an address it cannot read as it is', () => {
    expect(storageOf('storage')).toEqual({ provider: null, name: 'storage', place: null });
});
