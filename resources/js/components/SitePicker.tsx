import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';

import { Check, ChevronDown, X } from '@/components/icons';
import { useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { loadSearchIndex, loadsSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { searchSites } from '@/lib/siteSearch';
import type { PublicId } from '@/types/models';
import type { SiteOption } from '@/types/pages';
import type { PaletteSite } from '@/types/shared';

import { control } from './Field';
import { SearchStatus } from './SearchStatus';

const MOST = 50;

/** Picks one of many sites, or all of them, by typing. For a few sites a select is lighter. */
export function SitePicker({
    site,
    among,
    onPick,
    className,
}: {
    site: SiteOption | null;
    /** Leaves out sites that this page does not show. */
    among: (site: PaletteSite) => boolean;
    onPick: (site: PublicId | null) => void;
    className?: string;
}) {
    const { index } = useSearchIndex();
    const [open, setOpen] = useState(false);
    const [query, setQuery] = useState('');
    const [picked, setPicked] = useState<PublicId | null | undefined>(undefined);
    const fieldRef = useRef<HTMLDivElement>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const inputRef = useRef<HTMLInputElement>(null);
    const listId = useId();

    const found = open ? searchSites((index?.sites ?? []).filter(among), query) : [];
    const shown = found.slice(0, MOST);
    const all = index && !query.trim() ? [{ id: null, name: 'All sites', domain: '' }] : [];
    const options: Array<{ id: PublicId | null; name: string; domain: string }> = [...all, ...shown];
    // Until someone moves it is the best match, or the site that is set.
    const wanted = picked === undefined && !query.trim() ? (site?.id ?? null) : picked;
    const at = Math.max(
        0,
        options.findIndex((option) => option.id === wanted),
    );

    function show() {
        void loadSearchIndex();
        if (!open) {
            setQuery('');
            setPicked(undefined);
            setOpen(true);
        }
    }

    function pick(id: PublicId | null) {
        setOpen(false);
        if (id !== (site?.id ?? null)) onPick(id);
    }

    function move(step: number) {
        if (!open) {
            show();
        } else if (options.length) {
            setPicked(options[(at + step + options.length) % options.length].id);
        }
    }

    function onKeyDown(event: KeyboardEvent) {
        if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault();
            move(event.key === 'ArrowDown' ? 1 : -1);
        } else if (event.key === 'Enter' && open && options[at]) {
            event.preventDefault();
            pick(options[at].id);
        } else if (event.key === 'Escape' && open) {
            event.preventDefault();
            setOpen(false);
        }
    }

    useEffect(() => {
        if (!open) return;
        const onLeave = (event: Event) => {
            const target = event.target as Node;
            if (!fieldRef.current?.contains(target) && !listRef.current?.contains(target)) setOpen(false);
        };
        document.addEventListener('pointerdown', onLeave);
        document.addEventListener('focusin', onLeave);
        return () => {
            document.removeEventListener('pointerdown', onLeave);
            document.removeEventListener('focusin', onLeave);
        };
    }, [open]);

    useEffect(() => {
        if (open) document.getElementById(`${listId}-${at}`)?.scrollIntoView({ block: 'nearest' });
    }, [open, at, listId]);

    const list = useSurface(
        listRef,
        open && (
            <div
                ref={listRef}
                className="ui-popover absolute top-[calc(100%+4px)] left-0 z-40 w-full min-w-[min(20rem,calc(100vw-2rem))] rounded-lg border border-line-strong bg-overlay shadow-[0_8px_24px_-6px_var(--s-shadow-strong)]"
            >
                <div
                    id={listId}
                    role="listbox"
                    aria-label="Sites"
                    className="max-h-[min(18rem,45dvh)] overflow-y-auto overscroll-contain p-1"
                >
                    <SearchStatus rows={6} />
                    {index && options.length === 0 && (
                        <p className="px-2.5 py-2 text-[12px] text-fg-muted">No site has this name or domain.</p>
                    )}
                    {options.map((option, place) => {
                        const current = option.id === (site?.id ?? null);
                        return (
                            <div
                                key={option.id ?? 'all'}
                                id={`${listId}-${place}`}
                                role="option"
                                aria-selected={place === at}
                                aria-current={current || undefined}
                                onMouseMove={() => setPicked(option.id)}
                                onClick={() => pick(option.id)}
                                className={cn(
                                    'flex min-h-8 cursor-pointer items-center gap-2 rounded-md px-2.5 py-1 text-[12.5px] max-sm:min-h-11 pointer-coarse:min-h-11',
                                    place === at && 'bg-selected shadow-[inset_2px_0_0_var(--color-accent-fg)]',
                                )}
                            >
                                <span title={option.name} className="min-w-0 flex-1 truncate text-fg">
                                    {option.name}
                                </span>
                                {option.domain && (
                                    <span
                                        title={option.domain}
                                        className="max-w-[55%] truncate font-mono text-[10.5px] text-fg-subtle"
                                    >
                                        {option.domain}
                                    </span>
                                )}
                                {current && <Check size={14} aria-hidden="true" className="shrink-0 text-accent-fg" />}
                            </div>
                        );
                    })}
                    {found.length > shown.length && (
                        <p className="px-2.5 py-1.5 text-[11.5px] text-fg-subtle">
                            {formatNumber(found.length - shown.length)} more, type to find one
                        </p>
                    )}
                </div>
            </div>
        ),
        fieldRef,
    );

    return (
        <div ref={fieldRef} className={cn('relative', className)} {...loadsSearchIndex}>
            <input
                ref={inputRef}
                role="combobox"
                aria-label="Site"
                aria-expanded={open}
                aria-controls={open ? listId : undefined}
                aria-autocomplete="list"
                aria-activedescendant={open && options[at] ? `${listId}-${at}` : undefined}
                value={open ? query : (site?.name ?? '')}
                // While it is open the field is empty to type in, and still says what is set.
                placeholder={site?.name ?? 'All sites'}
                title={open ? undefined : (site?.domain ?? undefined)}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                onClick={show}
                onChange={(event) => {
                    show();
                    setQuery(event.target.value);
                    setPicked(undefined);
                }}
                onKeyDown={onKeyDown}
                className={cn(control, 'pr-8 text-ellipsis max-sm:min-h-11', !site && !open && 'placeholder:text-fg')}
            />
            {site ? (
                <button
                    type="button"
                    aria-label="Show all sites"
                    onClick={() => {
                        pick(null);
                        inputRef.current?.focus();
                    }}
                    className="tap-compact absolute top-1/2 right-1.5 grid size-6 -translate-y-1/2 place-items-center rounded-sm text-fg-muted hover:text-fg"
                >
                    <X size={14} aria-hidden="true" />
                </button>
            ) : (
                <ChevronDown
                    size={14}
                    aria-hidden="true"
                    className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-fg-muted"
                />
            )}
            {list}
        </div>
    );
}
