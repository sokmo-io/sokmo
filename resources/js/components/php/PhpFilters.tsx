import { Picker, type PickOption } from '@/components/Picker';
import type { PhpSites } from '@/hooks/usePhpSites';
import { useWide } from '@/hooks/useWide';
import { plural } from '@/lib/format';
import type { NamedExtension, SiteRow } from '@/types/models';
import type { PhpFilter } from '@/types/pages';

import { ExtensionMark } from './ExtensionMark';

export const phpValueWords = { changed: 'Changed PHP values', standard: 'Standard PHP values' };

const everySite: PickOption = { value: '', label: 'All sites' };

function extensionOption(one: NamedExtension & { sites: number }): PickOption {
    const { id, called, name, sites } = one;
    const same = name.toLowerCase() === called.toLowerCase();
    return {
        value: id,
        label: name,
        hint: same ? plural(sites, 'site') : `${called} · ${plural(sites, 'site')}`,
        icon: <ExtensionMark one={one} size={16} />,
    };
}

/** Two filters for a list with PHP sites. Each shows once there is something to choose, or while it is on. */
export function PhpFilters({ php: { filter, choices, asked, set } }: { php: PhpSites }) {
    const wide = useWide();
    const extensions = choices?.extensions ?? [];
    const on = filter?.extension;
    const known = !on || extensions.some(({ id }) => id === on.id) ? extensions : [...extensions, { ...on, sites: 0 }];
    const { changed = 0, standard = 0 } = choices ?? {};
    return (
        <>
            {known.length > 0 && (
                <Picker
                    label="PHP extension"
                    size="bar"
                    value={asked.extension}
                    text={wide && !asked.extension ? 'PHP extension' : undefined}
                    searchPlaceholder="Find an extension"
                    options={[everySite, ...known.map(extensionOption)]}
                    onChange={(extension) => set({ extension })}
                    className="max-w-56"
                />
            )}
            {((changed > 0 && standard > 0) || asked.values) && (
                <Picker
                    label="PHP values"
                    size="bar"
                    value={asked.values}
                    text={
                        wide ? (phpValueWords[asked.values as keyof typeof phpValueWords] ?? 'PHP values') : undefined
                    }
                    options={[
                        everySite,
                        { value: 'changed', label: 'Changed', hint: plural(changed, 'site') },
                        { value: 'standard', label: 'Standard', hint: plural(standard, 'site') },
                    ]}
                    onChange={(values) => set({ values })}
                />
            )}
        </>
    );
}

/** What somebody changed, for the row of a site: "memory" or "3 values". A value with a long name only counts:
 * the name of the site needs the room. */
export function phpWord({ php_changed: changed = [] }: SiteRow) {
    const [first] = changed;
    if (!first) return undefined;
    return changed.length > 1 || first.length > 12 ? plural(changed.length, 'value') : first;
}

/** The first line of the page, such as "4 sites use ImageMagick". */
export function phpSentence({ extension, values }: PhpFilter, sites: number): string {
    const one = sites < 2;
    const what = [
        extension && `${one ? 'uses' : 'use'} ${extension.name}`,
        values && `${one ? 'has' : 'have'} ${values} PHP values`,
    ];
    return `${sites === 0 ? 'No site' : plural(sites, 'site')} ${what.filter(Boolean).join(' and ')}.`;
}
