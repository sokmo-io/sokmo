import { formatList, plural } from '@/lib/format';
import type { ServerComposer } from '@/types/models';

/** So many names are read at a glance. */
const NAMES = 3;

export function composerUsers(sites: string[]): string {
    if (sites.length === 0) return 'No site builds with it now';
    if (sites.length <= NAMES) return `${formatList(sites)} ${sites.length === 1 ? 'builds' : 'build'} with it`;
    return `${sites[0]}, ${sites[1]} and ${plural(sites.length - 2, 'more site', 'more sites')} build with it`;
}

export interface ComposerStop {
    is: 'before' | 'now' | 'newest';
    version: string;
    about: string;
}

/** The versions that are there, the oldest first. */
export function composerStops({ version, before, newest }: ServerComposer): ComposerStop[] {
    return [
        ...(before && before !== version ? [{ is: 'before' as const, version: before, about: 'the one before' }] : []),
        { is: 'now' as const, version, about: newest === version ? 'in use, the newest' : 'in use' },
        ...(newest && newest !== version ? [{ is: 'newest' as const, version: newest, about: 'the newest' }] : []),
    ];
}
