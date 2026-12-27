import type { EnvKey } from '@/types/models';

type KeyType = EnvKey['type'];

/** Names that sound like a secret. The server has the same lists for new keys (`environments::default_type`). */
const SENSITIVE = /KEY|SECRET|TOKEN|PASSWORD|PASS|PASSWD|PRIVATE|CREDENTIAL|AUTH|SALT|DSN/;

/** What services give out for the browser, although its name sounds like a secret. Always whole parts of a name. */
const PUBLIC =
    /^VITE_(.+_)?((PUBLIC|PUBLISHABLE|MAPS?|MAPBOX|MAPTILER)(_.+)?|ANON_KEY|SITE_?KEY|CLIENT_ID|AUTH_DOMAIN|(PUSHER|REVERB)_APP_KEY|STRIPE_KEY|FIREBASE_API_KEY|SENTRY_DSN|(ALGOLIA|MEILISEARCH|TYPESENSE)_SEARCH_(API_)?KEY|POSTHOG_KEY)$/;

/** Never for a browser, whatever type somebody chose. */
const NEVER = /SECRET|PASSW|(^|_)PASS(_|$)|PRIVATE|CREDENTIAL/;
/** Takes a name off the public ones, such as `MAPS_SERVER_KEY`. */
const NOT_PUBLIC = /AUTH_TOKEN|_(NON|NOT|PERSONAL|ADMIN|SERVER|SERVICE|MANAGEMENT)(_|$)/;
/** How services begin a value that they call secret themselves. */
const SECRET_VALUE = /^(sk|rk)[._-]/;

const madeForBrowser = (name: string) => PUBLIC.test(name) && !NEVER.test(name) && !NOT_PUBLIC.test(name);

export function defaultType(key: string, value: string): KeyType {
    const name = key.toUpperCase();
    const credentials = name.endsWith('_URL') && /:\/\/[^/?#]*@/.test(value);
    if (credentials) return 'secret';
    if (madeForBrowser(name) && !SECRET_VALUE.test(value.trim())) return 'config';
    return SENSITIVE.test(name) || name === 'DATABASE_URL' || name === 'REDIS_URL' ? 'secret' : 'config';
}

export const soundsSecret = (key: string) => SENSITIVE.test(key.toUpperCase());

/** Whether a value has perhaps no place in a browser. A key that is marked Secret never has. */
export function maybePrivate(key: string, type?: KeyType): boolean {
    const name = key.toUpperCase();
    if (NEVER.test(name)) return true;
    return type ? type === 'secret' : SENSITIVE.test(name) && !madeForBrowser(name);
}
