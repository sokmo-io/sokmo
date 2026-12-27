import { placeOf } from './places';

interface Service {
    /** The provider, as `ProviderMark` knows it. */
    provider: string;
    /** "Cloudflare R2" */
    name: string;
    /** The end of every address of this service. */
    ends: string;
}

const services: Service[] = [
    { provider: 'digitalocean', name: 'DigitalOcean Spaces', ends: 'digitaloceanspaces.com' },
    { provider: 'cloudflare', name: 'Cloudflare R2', ends: 'r2.cloudflarestorage.com' },
    { provider: 'aws', name: 'Amazon S3', ends: 'amazonaws.com' },
    { provider: 'backblaze', name: 'Backblaze B2', ends: 'backblazeb2.com' },
    { provider: 'hetzner', name: 'Hetzner Object Storage', ends: 'your-objectstorage.com' },
    { provider: 'google', name: 'Google Cloud Storage', ends: 'storage.googleapis.com' },
    { provider: 'wasabi', name: 'Wasabi', ends: 'wasabisys.com' },
    { provider: 'scaleway', name: 'Scaleway Object Storage', ends: 'scw.cloud' },
    { provider: 'ovh', name: 'OVHcloud Object Storage', ends: 'cloud.ovh.net' },
    { provider: 'vultr', name: 'Vultr Object Storage', ends: 'vultrobjects.com' },
    { provider: 'akamai', name: 'Akamai Object Storage', ends: 'linodeobjects.com' },
];

/** Their region codes look like those of a provider that means other cities by them. */
const placeless = new Set(['wasabi', 'backblaze', 'cloudflare', 'akamai']);

function hostOf(endpoint: string) {
    try {
        return new URL(endpoint).hostname.replace(/\.$/, '');
    } catch {
        return '';
    }
}

export interface Storage {
    /** Null for a service that Sokmo does not know, such as one of your own. */
    provider: string | null;
    /** "DigitalOcean Spaces", or the address. */
    name: string;
    /** "Singapore", when it is known. */
    place: string | null;
}

/** Whose storage an S3 endpoint is, and where it stands. */
export function storageOf(endpoint: string, region?: string | null): Storage {
    const host = hostOf(endpoint);
    const service = services.find(({ ends }) => host === ends || host.endsWith(`.${ends}`));
    if (!service) return { provider: null, name: host || endpoint, place: null };
    const place = placeless.has(service.provider) ? null : placeOf(service.provider, region);
    return { provider: service.provider, name: service.name, place: place?.country ? place.city : null };
}
