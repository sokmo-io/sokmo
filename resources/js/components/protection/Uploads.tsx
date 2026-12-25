import { useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Alert, CircleCheck, Eye, Info, Shield, Upload, X, type GlyphComponent } from '@/components/icons';
import { DisguisedFile, FileStack, PageFile, PhotoFile, UnknownFile } from '@/components/icons/Files';
import { Switch } from '@/components/Switch';
import type { ProtectionSave } from '@/hooks/useProtection';
import { cn } from '@/lib/cn';
import { formatCompact, formatNumber, pluralWord } from '@/lib/format';
import { NORMAL, WOULD_BE_REFUSED } from '@/lib/protection';
import { ALL_KINDS, ARRIVE_NEEDS, checkFails, filesShown, looksAtFiles } from '@/lib/uploads';
import type { ProtectionFiles, SiteDetail, SiteProtection } from '@/types/models';

interface Way {
    key: string;
    File: typeof PhotoFile;
    count?: number;
    word: string;
    /** For a word that can be longer than the row. */
    title?: string;
    about: string;
    line: 'good' | 'unsure' | 'stops' | 'counted';
    mark: ReactNode;
}

const Mark = ({ of: Glyph, className }: { of: GlyphComponent; className: string }) => (
    <Glyph size={18} className={className} />
);

/** Up to here a number has room on a phone. */
const LONG = 100_000;

const Count = ({ children }: { children: number }) =>
    children < LONG ? (
        formatNumber(children)
    ) : (
        <>
            <span className="@max-[539px]:hidden">{formatNumber(children)}</span>
            <span className="@min-[540px]:hidden">{formatCompact(children)}</span>
        </>
    );

/** What happened to the files that visitors sent. Nothing while the check of them is off. */
export function Uploads({
    site,
    protection,
    files,
    refused,
    when,
    empty,
    className,
}: {
    site: SiteDetail;
    protection: SiteProtection;
    files: ProtectionFiles;
    /** As in the list of what was refused. */
    refused: number;
    when: string;
    /** The sentence when nobody sent a file. */
    empty: string;
    className?: string;
}) {
    const { mode, uploads } = protection;
    const { arrive, open } = uploads;
    const looks = looksAtFiles(protection);
    const fails = checkFails(protection);
    const note = fails ? ARRIVE_NEEDS.file : arrive.needs === 'own_prepend' ? ARRIVE_NEEDS.own_prepend : undefined;
    if (mode === 'off' || !uploads.on || (!looks && !open.on && !note)) return null;
    const shown = filesShown(protection, files, refused);
    // They can be from before somebody turned the check off.
    const counted = looks || shown.sent > 0;
    const watch = mode === 'watch';
    const ways: Way[] = [
        {
            key: 'reached',
            File: PhotoFile,
            count: shown.reached,
            word: watch ? NORMAL : 'reached the app',
            title: watch ? undefined : `Reached ${site.name}`,
            about: shown.scripts === null ? 'Photos, documents and others' : 'Photos and documents',
            line: 'good',
            mark: <Mark of={CircleCheck} className="text-success-fg" />,
        },
        {
            key: 'scripts',
            File: PageFile,
            count: shown.scripts ?? 0,
            word: 'open without scripts',
            about: 'SVG and HTML files',
            line: 'good',
            mark: <Mark of={Shield} className="text-success-fg" />,
        },
        {
            key: 'unchecked',
            File: UnknownFile,
            count: shown.unchecked,
            word: shown.unchecked === 1 ? 'was not checked' : 'were not checked',
            about: shown.unchecked === 1 ? 'The check failed, so it passed' : 'The check failed, so they passed',
            line: 'unsure',
            mark: <Mark of={Alert} className="text-attention-fg" />,
        },
        {
            key: 'refused',
            File: DisguisedFile,
            count: shown.refused,
            word: watch ? WOULD_BE_REFUSED : 'refused',
            about: ALL_KINDS,
            line: watch ? 'counted' : 'stops',
            mark: watch ? (
                <Mark of={Eye} className="text-fg-muted" />
            ) : (
                <span className="grid size-[18px] place-items-center rounded-[5px] bg-fg-subtle text-panel">
                    <X size={12} strokeWidth={2} />
                </span>
            ),
        },
    ].filter(({ count }) => count > 0) as Way[];
    return (
        <Card as="section" aria-labelledby="protection-uploads" className={cn('overflow-hidden', className)}>
            <CardHeader
                id="protection-uploads"
                title="Uploaded files"
                icon={Upload}
                description={counted ? when : undefined}
                beside
            />
            {counted && shown.sent === 0 && (
                <p className="border-t border-line-muted px-4 py-7 text-center text-[12.5px] leading-[18px] text-fg-muted">
                    {empty}
                </p>
            )}
            {shown.sent > 0 && (
                <div className="@container border-t border-line-muted">
                    <div className="grid grid-cols-[78px_minmax(0,1fr)] px-3 py-4 @min-[540px]:grid-cols-[148px_minmax(0,1fr)] @min-[540px]:px-4 @min-[540px]:py-[26px]">
                        <div className="flex min-w-0 flex-col items-center justify-center rounded-[11px] border border-line-strong bg-raised px-1 py-3 text-center">
                            <FileStack height={82} className="h-auto w-[62px] @min-[540px]:w-[110px]" />
                            <b className="num mt-3 text-[18px] leading-6 font-semibold tracking-[-0.01em] @min-[540px]:mt-4 @min-[540px]:text-[20px]">
                                <Count>{shown.sent}</Count>
                            </b>
                            <span className="text-[12px] leading-4 text-fg-muted">
                                {pluralWord(shown.sent, 'file')} sent
                            </span>
                        </div>
                        <div
                            className={cn(
                                'relative grid content-center gap-3 pl-[22px] @min-[540px]:gap-[13px] @min-[540px]:pl-16',
                                ways.length > 1 ? 'auto-rows-[minmax(67px,1fr)]' : 'auto-rows-[minmax(67px,auto)]',
                            )}
                        >
                            <Curves lines={ways.map(({ line }) => line)} />
                            <ul className="contents">
                                {ways.map((way) => (
                                    <WayRow key={way.key} way={way} />
                                ))}
                            </ul>
                        </div>
                    </div>
                </div>
            )}
            {!counted && open.on && (
                <div className="flex items-center gap-3.5 border-t border-line-muted px-4 py-4">
                    <PageFile height={45} />
                    <div className="min-w-0 flex-1">
                        <p className="text-[13px] leading-5 font-medium">
                            {watch ? 'Open as before' : 'Open without scripts'}
                        </p>
                        <p className="text-[12px] leading-4 text-pretty text-fg-muted">
                            {watch
                                ? 'With On, SVG and HTML files open without scripts.'
                                : 'SVG and HTML files show, but run nothing.'}
                        </p>
                    </div>
                    {!watch && <Mark of={Shield} className="text-success-fg" />}
                </div>
            )}
            {(note || (!looks && arrive.needs !== 'php')) && (
                <Note warns={fails}>{note ?? 'Files are not checked when they arrive.'}</Note>
            )}
            {files.at_least && shown.sent > 0 && (
                <Note>The server could not count all of them, so there were more.</Note>
            )}
        </Card>
    );
}

const Note = ({ warns = false, children }: { warns?: boolean; children: ReactNode }) => (
    <p
        className={cn(
            'flex gap-2.5 border-t border-line-muted px-4 py-2.5 text-[12px] leading-4 text-pretty text-fg-muted',
            warns && 'bg-attention-muted text-fg',
        )}
    >
        {warns && <Alert size={16} aria-hidden="true" className="shrink-0 text-attention-fg" />}
        <span className="min-w-0">{children}</span>
    </p>
);

function WayRow({ way: { File, count, word, title, about, line, mark } }: { way: Way }) {
    return (
        <li
            className={cn(
                'flex min-w-0 items-center gap-2.5 rounded-[11px] border px-2.5 py-2 @min-[540px]:gap-4 @min-[540px]:px-4',
                line === 'unsure' ? 'border-attention-line bg-attention-muted' : 'border-line',
            )}
        >
            <File height={45} className="h-auto w-8 shrink-0 @min-[540px]:w-9 @max-[319px]:hidden" />
            <div className="min-w-0 flex-1">
                <p title={title} className={cn('text-[13px] leading-5', title && '-my-1 truncate py-1')}>
                    <b className="num mr-1.5 text-[16px] font-semibold tracking-[-0.01em]">
                        <Count>{count ?? 0}</Count>
                    </b>
                    {word}
                </p>
                <p className="text-[12px] leading-4 text-pretty text-fg-muted">{about}</p>
            </div>
            <span aria-hidden="true" className="shrink-0">
                {mark}
            </span>
        </li>
    );
}

const strokes: Record<Way['line'], string> = {
    good: 'stroke-success-emphasis',
    unsure: 'stroke-attention-emphasis',
    stops: 'stroke-fg-subtle',
    counted: 'stroke-fg-subtle [stroke-dasharray:7_5]',
};

/**
 * From the pile to each row. All rows have one height, and the drawing is one gap taller than they are, so the
 * middle of a row is where its share of the drawing has it.
 */
function Curves({ lines }: { lines: Way['line'][] }) {
    const middle = (at: number) => ((at + 0.5) / lines.length) * 100;
    return (
        <svg
            aria-hidden="true"
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            fill="none"
            className="absolute -top-1.5 left-0 h-[calc(100%+12px)] w-[22px] @min-[540px]:-top-[6.5px] @min-[540px]:h-[calc(100%+13px)] @min-[540px]:w-16"
        >
            {lines
                .map((line, at) => (
                    <path
                        key={at}
                        vectorEffect="non-scaling-stroke"
                        strokeWidth="2"
                        className={strokes[line]}
                        d={`M0 50C55 50 45 ${middle(at)} 100 ${middle(at)}`}
                    />
                ))
                .toReversed()}
        </svg>
    );
}

/** The two parts of the check: when a file arrives, and when somebody opens it. */
export function UploadsDialog({
    open,
    site,
    protection,
    save,
    onClose,
}: {
    open: boolean;
    site: SiteDetail;
    protection: SiteProtection;
    save: ProtectionSave;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            locked={save.busy}
            title="Uploaded files"
            description={`What Sokmo does with files that visitors send to ${site.name}.`}
            className="w-[min(560px,calc(100vw-2rem))]"
        >
            <UploadsForm protection={protection} save={save} onClose={onClose} />
        </Dialog>
    );
}

function UploadsForm({
    protection: { mode, uploads },
    save,
    onClose,
}: {
    protection: SiteProtection;
    save: ProtectionSave;
    onClose: () => void;
}) {
    // The server goes on trying to write its file, so that choice stays free.
    const needs = uploads.arrive.needs === 'file' ? null : uploads.arrive.needs;
    const fails = uploads.arrive.on && uploads.arrive.needs === 'file';
    const [arrive, setArrive] = useState(uploads.arrive.on);
    const [opens, setOpens] = useState(uploads.open.on);
    const change = {
        ...(!needs && arrive !== uploads.arrive.on && { arrive }),
        ...(opens !== uploads.open.on && { open: opens }),
    };
    return (
        <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
                event.preventDefault();
                save.put('dialog', { uploads: change }, onClose);
            }}
        >
            <ol className="flex flex-col">
                <Step
                    icon={Upload}
                    when="When a file arrives"
                    name="Refuse scripts"
                    about={needs || fails ? ARRIVE_NEEDS[needs ?? 'file'] : 'Also when they pretend to be a photo.'}
                    on={!needs && arrive}
                    disabled={needs !== null || save.busy}
                    onChange={setArrive}
                    joined
                />
                <Step
                    icon={Eye}
                    when="When somebody opens it"
                    name="Open without scripts"
                    about="SVG and HTML files show, but run nothing."
                    on={opens}
                    disabled={save.busy}
                    onChange={setOpens}
                />
            </ol>
            {mode === 'watch' && (
                <p className="grid grid-cols-[16px_minmax(0,1fr)] gap-2.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">
                    <span className="grid h-[18px] place-items-center text-fg-muted">
                        <Info size={16} aria-hidden="true" />
                    </span>
                    {needs
                        ? 'While Sokmo watches, files open as before. This starts with On.'
                        : 'While Sokmo watches, it only counts. Both start with On.'}
                </p>
            )}
            <FormAlert messages={save.refusedAt('dialog')} />
            <ActionBar cancel={onClose} busy={save.busy}>
                <Button
                    type="submit"
                    disabled={Object.keys(change).length === 0}
                    loading={save.busy}
                    loadingText="Saving"
                >
                    Save
                </Button>
            </ActionBar>
        </form>
    );
}

function Step({
    icon: Glyph,
    when,
    name,
    about,
    on,
    disabled,
    onChange,
    joined = false,
}: {
    icon: GlyphComponent;
    when: string;
    name: string;
    about: string;
    on: boolean;
    disabled: boolean;
    onChange: (on: boolean) => void;
    /** A line goes on to the next one. */
    joined?: boolean;
}) {
    return (
        <li className={cn('grid grid-cols-[34px_minmax(0,1fr)] gap-x-3.5', joined && 'pb-6')}>
            <span className="relative">
                <span className="grid size-[34px] place-items-center rounded-lg border border-line-strong bg-raised text-accent-fg">
                    <Glyph size={16} aria-hidden="true" />
                </span>
                {joined && (
                    <i aria-hidden="true" className="absolute top-[34px] -bottom-6 left-[16.5px] w-px bg-line-strong" />
                )}
            </span>
            <div className="min-w-0">
                <h3 className="text-[12.5px] leading-[34px] font-normal text-fg-muted">{when}</h3>
                <label className="flex cursor-pointer items-center gap-4 has-disabled:cursor-default">
                    <span className="min-w-0 flex-1">
                        <span className="block text-[13px] leading-5 font-medium">{name}</span>
                        <span className="block text-[12px] leading-4 text-pretty text-fg-muted">{about}</span>
                    </span>
                    <Switch checked={on} disabled={disabled} onCheckedChange={onChange} />
                </label>
            </div>
        </li>
    );
}
