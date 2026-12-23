import { router, type InertiaLinkProps } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { ChevronsUpDown } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import type { PlacePart } from '@/lib/placeParts';
import { searchRows } from '@/lib/siteSearch';

import { Icon } from './Icon';
import { PartCount } from './PartCount';
import { PickList } from './PickList';
import { FEW, PickSurface } from './PickSurface';

/** What needs a look on the parts that are not open: "1 in Backups". */
function elsewhere<Tab extends string>(parts: PlacePart<Tab>[], tab: Tab) {
    const others = parts.filter((part) => part.tab !== tab && part.count);
    if (others.length === 0) return null;
    const value = others.reduce((sum, part) => sum + (part.count?.value ?? 0), 0);
    return {
        text: `${formatNumber(value)} in ${others.length === 1 ? others[0].label : 'other pages'}`,
        bad: others.some((part) => part.count?.tone === 'bad'),
    };
}

/**
 * The pages of a place on a phone or a tablet: a button that names the open one, and a sheet from the
 * bottom with all of them. On wider screens they are a menu beside the page (see PlaceMenu).
 */
export function PartPicker<Tab extends string>({
    name,
    tab,
    parts,
    visit,
}: {
    /** The site or the server. */
    name: string;
    tab: Tab;
    parts: PlacePart<Tab>[];
    /** How a part opens. */
    visit?: (tab: Tab) => Pick<InertiaLinkProps, 'component' | 'only' | 'pageProps'>;
}) {
    const [open, setOpen] = useState(false);
    const button = useRef<HTMLButtonElement>(null);
    const current = parts.find((part) => part.tab === tab);
    const other = elsewhere(parts, tab);
    const label = `Pages of ${name}`;
    const searchable = parts.length > FEW;
    if (!current) return null;
    return (
        <div className="lg:hidden">
            <button
                ref={button}
                type="button"
                aria-haspopup="dialog"
                aria-expanded={open}
                data-part={tab}
                onClick={() => setOpen(true)}
                className="ui-press flex min-h-14 w-full items-center gap-3 rounded-lg border border-line bg-panel py-2 pr-4 pl-2.5 text-left hover:border-line-strong sm:max-w-96"
            >
                <span
                    aria-hidden="true"
                    className="grid size-9 shrink-0 place-items-center rounded-md bg-accent-muted text-accent-fg"
                >
                    <Icon name={current.icon} size={18} />
                </span>
                <span className="flex min-w-0 flex-1 items-center gap-2 text-[15px] font-semibold text-fg">
                    <span className="sr-only">Page: </span>
                    {current.label}
                    {current.count && <PartCount count={current.count} />}
                </span>
                {other && (
                    <span className={cn('shrink-0 text-[12.5px]', other.bad ? 'text-danger-fg' : 'text-attention-fg')}>
                        {other.text}
                    </span>
                )}
                <ChevronsUpDown size={16} aria-hidden="true" className="shrink-0 text-fg-2" />
            </button>
            <PickSurface
                open={open ? 'sheet' : null}
                title={label}
                tall={searchable}
                trigger={button}
                onClose={() => setOpen(false)}
            >
                <PickList
                    label={label}
                    placeholder="Find a page or a setting"
                    searchable={searchable}
                    sheet
                    find={(query) =>
                        searchRows(parts, query, (part) => [part.label, `${part.about} ${part.finds ?? ''}`]).map(
                            (part) => ({
                                value: part.tab,
                                label: part.label,
                                hint: part.about,
                                icon: <Icon name={part.icon} size={18} className="text-fg-2" />,
                                mark: part.count && <PartCount count={part.count} />,
                                current: part.tab === tab,
                            }),
                        )
                    }
                    onPick={({ value }) => {
                        setOpen(false);
                        const part = parts.find((item) => item.tab === value);
                        if (part && part.tab !== tab)
                            router.visit(part.href, { preserveScroll: true, ...visit?.(part.tab) });
                    }}
                    onClose={() => setOpen(false)}
                />
            </PickSurface>
        </div>
    );
}
