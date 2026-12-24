import type { ArrivalWay, InFront, SiteArrival } from '@/types/models';

/** The most entries that one site can have. */
export const MAX_NETWORKS = 50;

/** The way that fits what stands in front of a domain. */
export const wayFor = (seen: InFront): Exclude<ArrivalWay, 'direct'> =>
    seen === 'cloudflare' ? 'cloudflare' : 'proxies';

/** What Sokmo saw in front of the site. Of two different things, the one that its suggestion is for. */
export const seenAt = ({ suggested }: SiteArrival): InFront | null =>
    suggested && (suggested === 'cloudflare' ? 'cloudflare' : 'other');

/** Nobody has set it, and Sokmo knows what fits: the card has the button for it. */
export const asksToSetUp = ({ how, suggested, blocked }: SiteArrival) =>
    how === 'direct' && suggested !== null && blocked === null;

/** Whether the app sees the address of each visitor. Who comes straight keeps theirs with every setting. */
export const tellsApart = (way: ArrivalWay, seen: InFront | null) => !seen || way === wayFor(seen);

/** The domains whose visitors all share the address of `seen`. */
export const domainsBehind = ({ domains }: SiteArrival, seen: InFront): string[] =>
    domains.filter(({ behind }) => behind === seen).map(({ name }) => name);

/** The networks of a home, an office or one provider. After saving, the panel says it itself (`private`). */
export const looksPrivate = (network: string) =>
    /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.|f[cd][0-9a-f]{2}:)/i.test(
        network.trim(),
    );

/** The one mistake that is told while somebody types. The panel checks everything when it saves. */
export const wholeInternet = (network: string) => /\/0+\s*$/.test(network);
