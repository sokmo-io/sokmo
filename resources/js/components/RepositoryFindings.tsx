import { useEffect, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Alert, Check, CircleDashed, Minus } from '@/components/icons';
import { PartMark, partName, RuntimeMark } from '@/components/icons/Chips';
import { OtherMark } from '@/components/icons/OtherApps';
import { Skeleton } from '@/components/Skeleton';
import { VersionList } from '@/components/VersionList';
import { cn } from '@/lib/cn';
import {
    appName,
    lookedFor,
    otherApps,
    phpReason,
    type AppKind,
    type FilledIn,
    type Finding,
    type FolderApp,
    type OtherApp,
    type Part,
    type PhpFindings,
    type Project,
} from '@/lib/findings';
import type { Runtime } from '@/types/models';

const marks = {
    found: { icon: Check, word: 'Found', tint: 'text-success-fg' },
    guessed: { icon: CircleDashed, word: 'Guess', tint: 'text-attention-fg' },
    not_found: { icon: Minus, word: 'Not found', tint: 'text-fg-muted' },
    yours: { icon: Check, word: 'You chose this', tint: 'text-accent-fg' },
};

const cell =
    'grid grid-cols-[1rem_minmax(0,1fr)] content-start gap-x-3 border-t border-line px-4 py-3 max-sm:py-2 max-sm:[&>svg]:mt-0.5';

/** Two columns where they fit. The keys get a whole row, and so does the last one without a neighbour. */
export function wide(rows: Finding[], index: number) {
    const paired = rows.filter((one) => one.id !== 'keys').length;
    return rows[index].id === 'keys' || (paired % 2 === 1 && index === paired - 1);
}

/** One answer of the card. `field` takes the place of the value while a person changes it. */
export function FindingCell({
    finding,
    runtime,
    chosen = false,
    whole = false,
    field,
    action,
}: {
    finding: Finding;
    runtime?: Runtime;
    /** A person chose this value, so no file says it. */
    chosen?: boolean;
    /** Takes both columns. */
    whole?: boolean;
    field?: ReactNode;
    action?: ReactNode;
}) {
    const certainty = chosen ? 'yours' : finding.certainty;
    const { icon: Mark, word, tint } = marks[certainty];
    return (
        <li className={cn(cell, whole && 'sm:col-span-2')}>
            <Mark size={16} aria-hidden="true" className={cn('shrink-0', tint)} />
            {/* On a phone the name, the value and its button stand on one line. */}
            <div
                className={cn(
                    'grid min-w-0 content-start',
                    // The button reaches 8 px below its line: a field there keeps clear of it.
                    field ? 'gap-2.5' : 'gap-1',
                    !field && 'max-sm:grid-cols-[4.75rem_minmax(0,1fr)_auto] max-sm:gap-x-2 max-sm:gap-y-0.5',
                )}
            >
                <div className={cn('flex min-h-4 items-center justify-between gap-3', !field && 'max-sm:contents')}>
                    <span className="text-xs leading-4 text-fg-muted max-sm:leading-5">{finding.label}</span>
                    {action && (
                        <div className={cn('-my-2 shrink-0', !field && 'max-sm:col-start-3 max-sm:row-start-1')}>
                            {action}
                        </div>
                    )}
                </div>
                {field || (
                    <p className="text-[13px] leading-5 [overflow-wrap:anywhere] text-fg max-sm:col-start-2 max-sm:row-start-1">
                        {runtime && (
                            <span className="mr-1.5 inline-block align-[-3px]">
                                <RuntimeMark runtime={runtime} />
                            </span>
                        )}
                        <span className="mr-2 font-medium">{finding.value}</span>
                        <span className={certainty === 'found' ? 'sr-only' : cn('mr-2 text-xs', tint)}>
                            {(!chosen && finding.word) || word}
                        </span>
                        {finding.file && !chosen && <code className="text-[11.5px] text-fg-muted">{finding.file}</code>}
                    </p>
                )}
                {finding.note && (
                    <p
                        className={cn(
                            'prose-width text-xs leading-relaxed text-fg-muted',
                            !field && 'max-sm:col-span-2 max-sm:col-start-2 max-sm:leading-[18px]',
                        )}
                    >
                        {finding.note}
                    </p>
                )}
            </div>
        </li>
    );
}

const chip = 'inline-flex min-h-7 items-center gap-1.5 rounded-md border px-2 text-xs leading-4';

/** The PHP version of a new site. The suggested one is chosen already, with the reason. */
export function PhpField({
    php,
    value,
    onChange,
    error,
}: {
    php: PhpFindings;
    value: string | null;
    onChange: (version: string) => void;
    error?: string;
}) {
    return (
        <div className="grid gap-2">
            <VersionList
                legend={
                    <span className="flex items-center gap-1.5">
                        <PartMark part="php" size={16} />
                        PHP version
                    </span>
                }
                name="php_version"
                value={value}
                onChange={onChange}
                error={error}
                options={php.choices.map(({ version, state, all_until, until, allowed, blocked_by }) => ({
                    value: version,
                    label: version,
                    until,
                    allUntil: all_until,
                    badge: version === php.suggested ? 'suggested' : state === 'new' ? 'new' : undefined,
                    refused: !allowed
                        ? `${blocked_by ?? 'Your app'} does not accept it`
                        : state === 'ended'
                          ? 'Gets no fixes any more'
                          : undefined,
                }))}
            />
            {!error && (
                <p className="prose-width text-xs leading-relaxed text-fg-muted">
                    {php.suggested && value !== php.suggested && `Sokmo suggests ${php.suggested}. `}
                    {phpReason(php)}
                </p>
            )}
        </div>
    );
}

const picture = 'grid gap-3 border-t border-line px-4 pt-4 pb-3';

/** The app: its logo and version, then a mark for each thing it is made of. */
export function AppPicture({
    runtime,
    kind,
    name,
    parts,
}: {
    runtime: Runtime;
    kind: AppKind;
    name: string;
    parts: Part[];
}) {
    return (
        <div className={picture}>
            <p className="flex items-center gap-3 text-[17px] leading-7 font-semibold tracking-[-0.01em] text-fg">
                <PartMark part={kind === 'laravel_php' ? 'laravel' : runtime} size={24} />
                <span className="min-w-0 [overflow-wrap:anywhere]">{name}</span>
            </p>
            {parts.length > 0 && (
                <ul aria-label="Made of" className="flex flex-wrap gap-1.5">
                    {parts.map(({ id, guess }, index) => (
                        <li
                            key={id}
                            // One after another, and all within a quarter of a second.
                            style={{ animationDelay: `${Math.min(index * 35, 210)}ms` }}
                            className={cn(
                                chip,
                                'animate-[cell-in_200ms_var(--ease-out)_backwards] text-fg',
                                guess ? 'border-dashed border-line-strong' : 'border-line bg-subtle',
                            )}
                        >
                            <PartMark part={id} />
                            {partName(id)}
                            {guess && <span className="text-attention-fg">guess</span>}
                        </li>
                    ))}
                </ul>
            )}
        </div>
    );
}

/** The last line of the card. It is there from the start, so the form below does not move. */
export function CardFoot({ action, children }: { action?: ReactNode; children?: ReactNode }) {
    return (
        <div className="flex min-h-11 items-center justify-between gap-3 border-t border-line px-4 py-1.5 text-xs text-fg-muted">
            <span role="status" className="flex min-w-0 items-center gap-2 leading-4 [overflow-wrap:anywhere]">
                {children}
            </span>
            {action && <span className="shrink-0">{action}</span>}
        </div>
    );
}

/** One thing that a person has to know or do. */
export function Need({ action, children }: { action?: ReactNode; children: ReactNode }) {
    return (
        <li className="flex items-start gap-2.5 border-t border-line px-4 py-2.5 text-xs leading-5 text-fg-2">
            <Alert size={16} aria-hidden="true" className="mt-0.5 shrink-0 text-attention-fg" />
            <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{children}</span>
            {action && <span className="-my-[3px] shrink-0">{action}</span>}
        </li>
    );
}

/** As tall as the picture of most apps, which comes in its place. After a while a person can stop waiting. */
export function FindingsLoading({ byHand }: { byHand: () => void }) {
    const [slow, setSlow] = useState(false);
    useEffect(() => {
        const timer = window.setTimeout(() => setSlow(true), 4000);
        return () => window.clearTimeout(timer);
    }, []);
    return (
        <>
            <div aria-hidden="true" className={picture}>
                <div className="flex h-7 items-center gap-3 text-[17px]">
                    <Skeleton className="size-[26px] shrink-0" />
                    <Skeleton className="w-44" />
                </div>
                <div className="flex flex-wrap gap-1.5">
                    {[74, 65, 107, 78, 97].map((width) => (
                        <span
                            key={width}
                            style={{ width }}
                            className="grid h-7 items-center rounded-md border border-line px-2 text-xs"
                        >
                            <Skeleton className="w-full" />
                        </span>
                    ))}
                </div>
            </div>
            <CardFoot
                action={
                    slow && (
                        <Button variant="default" size="sm" onClick={byHand}>
                            Fill it in yourself
                        </Button>
                    )
                }
            >
                {slow ? 'This takes longer than usual.' : 'Reading the repository…'}
            </CardFoot>
        </>
    );
}

const met = {
    lacking: { icon: CircleDashed, tint: 'text-attention-fg' },
    unread: { icon: Alert, tint: 'text-attention-fg' },
    missing: { icon: Minus, tint: 'text-fg-muted' },
};

/** The files that say what an app is, and what Sokmo met in their place. */
export function LookedFor({ project }: { project: Project | null | undefined }) {
    return (
        <ul className="grid gap-1.5 sm:grid-cols-3">
            {lookedFor(project).map(({ runtime, file, state, text }) => {
                const { icon: Mark, tint } = met[state];
                return (
                    <li
                        key={file}
                        className="flex min-w-0 items-center gap-2.5 rounded-md border border-line px-2.5 py-2 max-sm:py-1.5"
                    >
                        <RuntimeMark runtime={runtime} size={20} />
                        <span className="grid min-w-0 gap-0.5 text-xs leading-4 max-sm:flex max-sm:flex-1 max-sm:flex-wrap max-sm:justify-between max-sm:gap-x-3">
                            <code className="text-fg">{file}</code>
                            <span className="flex items-start gap-1 text-fg-muted">
                                <Mark size={12} aria-hidden="true" className={cn('mt-0.5 shrink-0', tint)} />
                                <span className="min-w-0 [overflow-wrap:anywhere]">{text}</span>
                            </span>
                        </span>
                    </li>
                );
            })}
        </ul>
    );
}

const markOf = (kind: AppKind) => (kind === 'laravel_php' ? 'laravel' : kind === 'laravel_rust' ? 'rust' : 'go');

function AppMark({ app, size }: { app: Pick<FolderApp, 'kind' | 'other'>; size?: number }) {
    if (app.kind) return <PartMark part={markOf(app.kind)} size={size} />;
    return app.other ? <OtherMark app={app.other} size={size} /> : null;
}

/** The last part of a folder is what people call the app. The rest only says where it is. */
function placeOf(folder: string) {
    const cut = folder.lastIndexOf('/');
    return { name: folder.slice(cut + 1), above: folder.slice(0, cut + 1) };
}

/** Rows without a hole: three beside each other, and what is left of them shared by two. */
function tileSpan(index: number, count: number) {
    const left = count % 3;
    const inPairs = count < 5 && count !== 3 ? count : left === 1 ? 4 : left;
    const last = index === count - 1;
    return cn(
        last && count % 2 === 1 ? 'sm:col-span-6' : 'sm:col-span-3',
        count > 1 && (index >= count - inPairs ? 'lg:col-span-3' : 'lg:col-span-2'),
    );
}

function AppTile({
    app,
    checked,
    onChange,
    alone,
    className,
}: {
    app: FolderApp;
    checked: boolean;
    onChange: () => void;
    alone: boolean;
    className: string;
}) {
    const { name, above } = placeOf(app.folder);
    return (
        <label
            className={cn(
                'ui-lift grid min-w-0 cursor-pointer grid-cols-[2.5rem_minmax(0,1fr)_auto] content-start items-center gap-3 rounded-lg border border-line bg-subtle p-3 hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted',
                'has-focus-visible:outline-2 has-focus-visible:outline-accent-fg',
                className,
            )}
        >
            <span className="grid size-10 place-items-center rounded-lg border border-line-muted bg-surface">
                <AppMark app={app} size={24} />
            </span>
            <span className={cn('grid min-w-0 gap-0.5', !alone && 'sm:order-3 sm:col-span-3')}>
                <span className="text-[13px] leading-5 font-semibold [overflow-wrap:anywhere] text-fg">{name}</span>
                <span className="text-[12px] leading-4 [overflow-wrap:anywhere] text-fg-muted">
                    {app.kind && appName(app.kind)}
                    {above && (
                        <>
                            {' in '}
                            <code className="text-[11.5px]">{above}</code>
                        </>
                    )}
                </span>
            </span>
            <input
                type="radio"
                name="folder"
                value={app.folder}
                checked={checked}
                onChange={onChange}
                className={cn('size-4 focus-visible:outline-none', !alone && 'sm:col-start-3 sm:mr-1')}
            />
        </label>
    );
}

/** An app that Sokmo cannot run: its mark, its name and where it is. */
function OtherAppChip({ app }: { app: FolderApp }) {
    return (
        <li className="flex min-w-0 items-center gap-2 rounded-full border border-line py-1 pr-3 pl-2 text-[12px] leading-4 text-fg-2">
            <AppMark app={app} size={16} />
            <span className="min-w-0 [overflow-wrap:anywhere]">
                {app.other && otherApps[app.other]} <code className="text-[11.5px] text-fg-muted">{app.folder}</code>
            </span>
        </li>
    );
}

/** The apps in the folders of a repository, one to choose. Those that Sokmo cannot run stand below them. */
export function FolderAppList({
    apps,
    more,
    value,
    onChange,
}: {
    apps: FolderApp[];
    more: number;
    value: string | null;
    onChange: (folder: string) => void;
}) {
    const ours = apps.filter((app) => app.kind);
    const others = apps.filter((app) => !app.kind);
    const left = more > 0 && (more === 1 ? 'One more folder was' : `${more} more folders were`) + ' not checked.';
    return (
        <div className="grid min-w-0 gap-4 border-t border-line px-4 py-4">
            <fieldset className="min-w-0">
                <legend className="mb-2 text-[13px] font-medium text-fg">
                    {ours.length === 1 ? 'The app is in a folder' : 'Which app is this site for?'}
                </legend>
                <div className="grid gap-2 sm:grid-cols-6">
                    {ours.map((app, index) => (
                        <AppTile
                            key={app.folder}
                            app={app}
                            checked={value === app.folder}
                            onChange={() => onChange(app.folder)}
                            alone={ours.length === 1}
                            className={tileSpan(index, ours.length)}
                        />
                    ))}
                </div>
            </fieldset>
            {others.length > 0 && (
                <div className="grid gap-2">
                    <p className="text-[12px] leading-4 text-fg-muted">
                        Also in this repository, but not {others.length === 1 ? 'a Laravel app' : 'Laravel apps'}:
                    </p>
                    <ul className="flex min-w-0 flex-wrap gap-1.5">
                        {others.map((app) => (
                            <OtherAppChip key={app.folder} app={app} />
                        ))}
                    </ul>
                </div>
            )}
            {left && <p className="text-[12px] leading-4 text-fg-muted">{left}</p>}
        </div>
    );
}

/** The same apps when Sokmo can run none of them. */
export function OtherAppList({ apps }: { apps: FolderApp[] }) {
    return (
        <ul className="flex min-w-0 flex-wrap gap-1.5 border-t border-line px-4 py-4">
            {apps.map((app) => (
                <OtherAppChip key={app.folder} app={app} />
            ))}
        </ul>
    );
}

/** Why there is no site to make of this yet: one title, one or two sentences, and where to go from here. */
export function Stopped({
    app,
    title,
    actions,
    children,
}: {
    app?: OtherApp;
    title: string;
    actions: ReactNode;
    children: ReactNode;
}) {
    return (
        <div role="status" className="grid gap-4 border-t border-line px-4 pt-4 pb-4">
            <div className="grid gap-1.5">
                <p className="flex items-center gap-3 text-[17px] leading-7 font-semibold tracking-[-0.01em] text-fg">
                    {app && <OtherMark app={app} size={24} />}
                    <span className="min-w-0 [overflow-wrap:anywhere]">{title}</span>
                </p>
                <div className="prose-width grid gap-1.5 text-[13px] leading-relaxed text-fg-2">{children}</div>
            </div>
            <div className="flex flex-wrap items-center gap-2">{actions}</div>
        </div>
    );
}

const runs: { kind: AppKind; file: string; needs: string }[] = [
    { kind: 'laravel_php', file: 'composer.json', needs: 'laravel/framework' },
    { kind: 'laravel_rust', file: 'Cargo.toml', needs: 'laravel-rust' },
    { kind: 'laravel_go', file: 'go.mod', needs: 'go.laravel.com' },
];

/** The apps that Sokmo runs, each with the file that says so. */
export function WhatSokmoRuns() {
    return (
        <ul className="grid gap-3.5">
            {runs.map(({ kind, file, needs }) => (
                <li key={kind} className="flex items-start gap-3">
                    <PartMark part={markOf(kind)} size={18} />
                    <span className="grid min-w-0 gap-0.5 [overflow-wrap:anywhere]">
                        <span className="font-medium text-fg">{appName(kind)}</span>
                        <span>
                            <code className="text-fg-2">{needs}</code> in <code className="text-fg-2">{file}</code>
                        </span>
                    </span>
                </li>
            ))}
        </ul>
    );
}

/** What the form took from the new branch, in place of what the last one said. */
export function BranchChanges({
    changes,
}: {
    changes: { id: keyof FilledIn; name: string; from: string; to: string }[];
}) {
    if (!changes.length) return null;
    return (
        <p
            role="status"
            className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-t border-line px-4 py-2.5 text-xs leading-5 text-fg-muted"
        >
            <span>Changed with the branch:</span>
            {changes.map(({ id, name, from, to }) => (
                <span key={id} className="min-w-0 [overflow-wrap:anywhere]">
                    {name} {from} <span aria-hidden="true">→</span>
                    <span className="sr-only">is now</span> <span className="font-medium text-fg">{to}</span>
                </span>
            ))}
        </p>
    );
}
