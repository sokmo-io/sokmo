import { useForm } from '@inertiajs/react';
import { useId, useRef, useState, type ClipboardEvent, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Dialog } from '@/components/Dialog';
import { control, ValidationMessage } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Info, Plus, Shield, X } from '@/components/icons';
import { looksPrivate, MAX_NETWORKS, seenAt, tellsApart, wholeInternet } from '@/lib/arrival';
import { cn } from '@/lib/cn';
import type { ArrivalWay, InFront, SiteArrival, SiteDetail } from '@/types/models';

import { NowAndAfter, WayMark } from './Pictures';

/** A longer list shows only its start, so that the picture below it stays near. */
const SHOWN = 5;

const ways: Record<ArrivalWay, { name: string; about: string; save: string }> = {
    direct: { name: 'Straight to the server', about: 'Nothing stands in between.', save: 'Save' },
    cloudflare: {
        name: 'Through Cloudflare',
        about: 'If the cloud beside your domain is orange in Cloudflare.',
        save: 'Use Cloudflare',
    },
    proxies: { name: 'Through your own proxy', about: 'Such as a load balancer.', save: 'Use this proxy' },
};
/** "The orange cloud" alone means nothing to somebody who never saw that page. */
const SEEN_CLOUDFLARE = 'The cloud beside your domain is orange in Cloudflare.';

export const wayName = (way: ArrivalWay) => ways[way].name;

interface Props {
    site: SiteDetail;
    arrival: SiteArrival;
}

/** Chooses how visitors reach a site, so that its app knows who they are. */
export function ArrivalDialog({ open, onClose, ...rest }: Props & { open: boolean; onClose: () => void }) {
    const [saving, setSaving] = useState(false);
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="How visitors arrive"
            description={<span className="font-mono text-[12px] [overflow-wrap:anywhere]">{rest.site.domain}</span>}
            locked={saving}
            className="ends-stay w-[min(600px,calc(100vw-2rem))]"
        >
            <ArrivalForm {...rest} close={onClose} onSaving={setSaving} />
        </Dialog>
    );
}

interface Entry {
    id: number;
    value: string;
    /** What the panel said about it, until it changes. */
    refused?: string;
}

function ArrivalForm({
    site,
    arrival,
    close,
    onSaving,
}: Props & { close: () => void; onSaving: (saving: boolean) => void }) {
    const seen = seenAt(arrival);
    const form = useForm({});
    const { proxies: listError, ...errors } = form.errors as Record<string, string | undefined>;
    const [way, setWay] = useState<ArrivalWay>(
        arrival.how === 'direct' && !arrival.blocked ? (arrival.suggested ?? 'direct') : arrival.how,
    );
    const next = useRef(0);
    const entry = (value: string): Entry => ({ id: next.current++, value });
    const [entries, setEntries] = useState<Entry[]>(() => {
        const saved = arrival.proxies.map(({ network }) => entry(network));
        return saved.length ? saved : [entry('')];
    });
    const [missing, setMissing] = useState(false);
    const list = useRef<HTMLDivElement>(null);
    const focus = (id: number) =>
        requestAnimationFrame(() => list.current?.querySelector<HTMLElement>(`[data-entry="${id}"]`)?.focus());

    const own = way === 'proxies';
    const sent = entries.filter(({ value }) => value.trim());
    const wrong = own && entries.some((one) => problemOf(one));
    // After a setup that failed, the same choice is one more try.
    const failed = site.setup_status === 'failed' && !site.setup_waiting;
    const same =
        !failed &&
        way === arrival.how &&
        (!own || sent.map(({ value }) => value.trim()).join() === arrival.proxies.map(({ network }) => network).join());

    function submit(event: FormEvent) {
        event.preventDefault();
        if (own && sent.length === 0) {
            setMissing(true);
            focus(entries[0].id);
            return;
        }
        form.transform(() => ({ how: way, proxies: own ? sent.map(({ value }) => value.trim()) : [] }));
        form.put(`/sites/${site.id}/arrival`, {
            preserveScroll: true,
            onStart: () => onSaving(true),
            onFinish: () => onSaving(false),
            onSuccess: close,
            onError: (said) => {
                const refused = sent.map((one, at) => ({ ...one, refused: said[`proxies.${at}`] }));
                const first = refused.find((one) => one.refused);
                if (!first) return;
                setEntries(refused);
                focus(first.id);
            },
        });
    }

    return (
        <form noValidate onSubmit={submit} className="flex min-h-0 flex-1 flex-col gap-4 text-[12.5px]">
            <div className="more-below -mx-4 flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto overscroll-contain px-4 sm:-mx-5 sm:px-5">
                {arrival.blocked && <Banner className="[&>div]:basis-0">{arrival.blocked}</Banner>}
                <Ways way={way} arrival={arrival} disabled={form.processing} onChange={setWay} />
                {own && (
                    <div ref={list} className="motion-safe:animate-fade-in">
                        <Networks
                            entries={entries}
                            error={missing ? 'Add the address of your proxy.' : listError}
                            disabled={form.processing}
                            entry={entry}
                            onChange={(changed) => {
                                setMissing(false);
                                if (listError) form.clearErrors();
                                setEntries(changed);
                            }}
                        />
                    </div>
                )}
                <NowAndAfter
                    now={{ through: seen ?? arrival.how, apart: tellsApart(arrival.how, seen) }}
                    after={
                        tellsApart(way, seen) ? { through: way, apart: true } : { through: seen ?? way, apart: false }
                    }
                    proxy={sent.find((one) => !one.value.includes('/') && !problemOf(one))?.value.trim()}
                />
                <Fact way={way} seen={seen} />
            </div>
            <FormAlert
                messages={Object.entries(errors).map(([key, said]) => (key.startsWith('proxies.') ? undefined : said))}
            />
            <ActionBar cancel={close} busy={form.processing}>
                <Button type="submit" disabled={same || wrong} loading={form.processing} loadingText="Saving">
                    {ways[way].save}
                </Button>
            </ActionBar>
        </form>
    );
}

const problemOf = ({ value, refused }: Entry) =>
    refused ?? (wholeInternet(value) ? 'This is the whole internet. Anybody could make up an address.' : undefined);

function Ways({
    way: chosen,
    arrival,
    disabled,
    onChange,
}: {
    way: ArrivalWay;
    arrival: SiteArrival;
    disabled: boolean;
    onChange: (way: ArrivalWay) => void;
}) {
    const group = useId();
    return (
        <div role="radiogroup" aria-label="How visitors arrive" className="grid gap-2">
            {(Object.keys(ways) as ArrivalWay[]).map((way) => {
                const on = way === chosen;
                const off = disabled || (arrival.blocked !== null && way !== 'direct');
                return (
                    <label
                        key={way}
                        className={cn(
                            'flex min-h-[58px] items-center gap-2.5 rounded-lg border px-3 py-2 transition-[border-color,background-color] duration-[120ms] min-[360px]:gap-3 sm:min-h-14 sm:px-3.5',
                            'has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-(--color-ring)',
                            on ? 'border-accent-fg bg-accent-muted' : 'border-line',
                            off
                                ? cn('cursor-not-allowed', !on && 'opacity-60')
                                : cn('cursor-pointer', !on && 'hover:border-line-strong'),
                        )}
                    >
                        <span
                            className={cn(
                                'grid size-6 shrink-0 place-items-center',
                                on ? 'text-accent-fg' : 'text-fg-muted',
                            )}
                        >
                            <WayMark way={way} size={way === 'cloudflare' ? 24 : 22} />
                        </span>
                        {/* Without room for both, the badge goes below the words. */}
                        <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1">
                            <span className="min-w-0 flex-[1_1_150px]">
                                <span
                                    className={cn(
                                        'block text-[13px] leading-5 font-medium',
                                        on ? 'text-fg' : 'text-fg-2',
                                    )}
                                >
                                    {ways[way].name}
                                </span>
                                <span className="block text-[12px] leading-4 text-pretty text-fg-muted">
                                    {way === 'cloudflare' && seenAt(arrival) === 'cloudflare'
                                        ? SEEN_CLOUDFLARE
                                        : ways[way].about}
                                </span>
                            </span>
                            {way === arrival.suggested && <ChoiceBadge mark="suggested" />}
                        </span>
                        <input
                            type="radio"
                            name={group}
                            value={way}
                            checked={on}
                            disabled={off}
                            // What is chosen may be off, and then it cannot have the focus.
                            data-autofocus={(arrival.blocked ? way === 'direct' : on) || undefined}
                            onChange={() => onChange(way)}
                            className="size-4 shrink-0 accent-accent-fg focus-visible:outline-none"
                        />
                    </label>
                );
            })}
        </div>
    );
}

function Networks({
    entries,
    error,
    disabled,
    entry,
    onChange,
}: {
    entries: Entry[];
    /** What is wrong with the whole list. */
    error?: string;
    disabled: boolean;
    entry: (value: string) => Entry;
    onChange: (entries: Entry[]) => void;
}) {
    const label = useId();
    const [all, setAll] = useState(false);
    const [fresh, setFresh] = useState<number>();
    const [cut, setCut] = useState(false);
    const add = useRef<HTMLButtonElement>(null);
    const full = entries.length >= MAX_NETWORKS;
    const folded = !all && entries.length > SHOWN + 1;

    function paste(event: ClipboardEvent, id: number) {
        const values = event.clipboardData
            .getData('text')
            .split(/[\s,;]+/)
            .filter(Boolean);
        if (values.length < 2) return;
        event.preventDefault();
        const kept = entries.filter((one) => one.id !== id || one.value.trim());
        const room = MAX_NETWORKS - kept.length;
        setCut(values.length > room);
        onChange([...kept, ...values.slice(0, room).map(entry)]);
    }

    return (
        <div role="group" aria-labelledby={label} className="flex flex-col gap-2">
            <h3 id={label} className="text-[12.5px] leading-[18px] font-medium">
                Addresses or networks of your proxy
            </h3>
            {entries.map((one, at) => {
                const { id, value } = one;
                const problem = problemOf(one) ?? (at === 0 ? error : undefined);
                if (folded && at >= SHOWN && !problem && id !== fresh) return null;
                const near = !problem && looksPrivate(value);
                return (
                    <div key={id} className="flex flex-col gap-1.5">
                        <div className="flex items-center gap-1">
                            <span className="relative min-w-0 flex-1">
                                <input
                                    data-entry={id}
                                    aria-label={`Address or network ${at + 1}`}
                                    aria-invalid={Boolean(problem)}
                                    aria-describedby={
                                        problem ? `${label}-${id}` : near ? `${label}-private` : undefined
                                    }
                                    autoFocus={id === fresh}
                                    className={cn(control, 'font-mono sm:text-[12.5px]', near && 'pr-[112px]')}
                                    placeholder="203.0.113.10"
                                    autoComplete="off"
                                    autoCapitalize="none"
                                    autoCorrect="off"
                                    spellCheck={false}
                                    disabled={disabled}
                                    value={value}
                                    onPaste={(event) => paste(event, id)}
                                    onChange={({ target }) =>
                                        onChange(
                                            entries.map((other) =>
                                                other.id === id ? { id, value: target.value } : other,
                                            ),
                                        )
                                    }
                                />
                                {near && (
                                    <span
                                        aria-hidden="true"
                                        className="pointer-events-none absolute inset-y-0 right-2.5 flex items-center text-[12px] text-fg-muted"
                                    >
                                        private network
                                    </span>
                                )}
                            </span>
                            {(entries.length > 1 || value) && (
                                <button
                                    type="button"
                                    aria-label={`Remove ${value || 'the empty address'}`}
                                    disabled={disabled}
                                    onClick={() => {
                                        const left = entries.filter((other) => other.id !== id);
                                        setCut(false);
                                        onChange(left.length ? left : [entry('')]);
                                        add.current?.focus();
                                    }}
                                    className="ui-press grid size-8 shrink-0 place-items-center rounded-md text-fg-muted hover:bg-hover hover:text-fg disabled:opacity-45 pointer-coarse:size-10"
                                >
                                    <X size={16} aria-hidden="true" />
                                </button>
                            )}
                        </div>
                        {problem && <ValidationMessage id={`${label}-${id}`}>{problem}</ValidationMessage>}
                    </div>
                );
            })}
            {entries.some(({ value }) => looksPrivate(value)) && (
                <p id={`${label}-private`} className="text-[12px] leading-4 text-pretty text-fg-muted">
                    Every machine in a private network may then say who a visitor is, not only your proxy.
                </p>
            )}
            <div className="flex flex-wrap items-center gap-2">
                <Button
                    ref={add}
                    size="sm"
                    variant="default"
                    icon={Plus}
                    disabled={disabled || full}
                    onClick={() => {
                        const one = entry('');
                        setFresh(one.id);
                        onChange([...entries, one]);
                    }}
                >
                    Add address
                </Button>
                {folded && (
                    <Button size="sm" variant="invisible" onClick={() => setAll(true)}>
                        Show all {entries.length}
                    </Button>
                )}
                {full && (
                    <p role="status" className="text-[12px] leading-4 text-fg-muted">
                        {cut ? `Only the first ${MAX_NETWORKS} are in the list.` : `A site can have ${MAX_NETWORKS}.`}
                    </p>
                )}
            </div>
        </div>
    );
}

/** One line about the choice that the picture cannot say. */
function Fact({ way, seen }: { way: ArrivalWay; seen: InFront | null }) {
    let icon: ReactNode = <Info size={16} aria-hidden="true" className="mt-px text-fg-muted" />;
    let says: string;
    if (!tellsApart(way, seen)) {
        says =
            seen === 'cloudflare'
                ? 'Sokmo sees Cloudflare in front of this site.'
                : 'Sokmo sees a proxy in front of this site, and it is not Cloudflare.';
    } else if (way === 'cloudflare') {
        icon = <Shield size={16} aria-hidden="true" className="mt-px text-fg-muted" />;
        says = 'Only Cloudflare may say who the visitor is. Sokmo keeps the list of its networks up to date.';
    } else return null;
    return (
        <p className="grid grid-cols-[16px_minmax(0,1fr)] gap-2.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">
            {icon}
            {says}
        </p>
    );
}
