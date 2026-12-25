import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Check, ChevronLeft, ChevronRight, Info, Trash } from '@/components/icons';
import {
    DisguisedFile,
    DocumentFile,
    DrawingFile,
    PageFile,
    PhotoFile,
    ScriptFile,
    SettingsFile,
    UnknownFile,
} from '@/components/icons/Files';
import { cn } from '@/lib/cn';
import { formatBytes, formatDate, formatDateTime, formatNumber, formatTime, plural } from '@/lib/format';
import { isLivewire, kindOf, refusalOf, whyNotAllowed, type FileKind } from '@/lib/uploads';
import type { ProtectionAllow, RefusedFile, SiteDetail, SiteProtection } from '@/types/models';

const saysArt: Record<FileKind, typeof PhotoFile> = {
    photo: PhotoFile,
    document: DocumentFile,
    drawing: DrawingFile,
    page: PageFile,
    script: ScriptFile,
    unknown: UnknownFile,
};

const isArt: Record<RefusedFile['why'], typeof PhotoFile> = {
    script: ScriptFile,
    code_in_picture: DisguisedFile,
    no_picture: UnknownFile,
    server_file: SettingsFile,
};

/** What the server said when somebody opened it. It stays so while they read, also when new ones come. */
export interface LookedAt {
    files: RefusedFile[];
    /** All of them. The server names the newest. */
    count: number;
    at: number;
}

const isToday = (at: string) => new Date(at).toDateString() === new Date().toDateString();

/** The refused files one by one: what each said it was, what it is, and where it came from. */
export function RefusedFiles({
    site,
    protection,
    looked,
    onTurn,
    onAllow,
    onClose,
}: {
    site: SiteDetail;
    protection: SiteProtection;
    looked?: LookedAt;
    onTurn: (at: number) => void;
    /** Missing for people who may only look. */
    onAllow?: (allow: ProtectionAllow) => void;
    onClose: () => void;
}) {
    const file = looked?.files[looked.at];
    const { name } = site;
    /** Too long for one half of the sheet. */
    const long = file && file.path.length > 26;
    const time = file && (isToday(file.at) ? `at ${formatTime(file.at)}` : `on ${formatDateTime(file.at)}`);
    return (
        <Dialog
            open={file !== undefined}
            onClose={onClose}
            title={file && refusalOf[file.why].title}
            description={
                file &&
                (file.refused === null
                    ? `Found ${time}.`
                    : file.refused
                      ? `Refused ${time}, before ${name} got it.`
                      : `Counted ${time}. ${name} got it, because Protection only watched.`)
            }
            className="w-[min(560px,calc(100vw-2rem))]"
        >
            {looked && file && (
                <>
                    <Compared file={file} />
                    <dl className="grid text-[12.5px] leading-5 sm:grid-cols-2 sm:gap-x-6">
                        <Known name="Page" mono wide={long}>
                            {file.path}
                        </Known>
                        <Known name="Visitor" mono>
                            {file.address}
                        </Known>
                        <Known name="Size">{formatBytes(file.size)}</Known>
                        <Known
                            wide={long}
                            name={`Same visitor ${protection.watch ? `since ${formatDate(protection.watch.started_at)}` : 'today'}`}
                        >
                            {plural(file.same_visitor, 'such file')}
                        </Known>
                    </dl>
                    <ul className="flex flex-col gap-2 text-[12.5px] leading-[18px] text-fg-2">
                        <Fact
                            mark={
                                file.refused === null ? (
                                    <Info size={16} aria-hidden="true" />
                                ) : (
                                    <Check size={16} aria-hidden="true" />
                                )
                            }
                        >
                            {file.refused === null
                                ? 'The server did not note whether your app got it.'
                                : file.refused
                                  ? 'Your app got a failed upload, so it can show its own error.'
                                  : 'Your app got the file as usual.'}
                        </Fact>
                        <Fact mark={<Trash size={16} aria-hidden="true" />}>Sokmo did not keep the file.</Fact>
                    </ul>
                    <Ask file={file} allowed={protection.allowed} onAllow={onAllow} />
                    <div className="flex items-center justify-end gap-3 max-sm:flex-col max-sm:items-stretch">
                        {looked.files.length > 1 && <Turn {...looked} onTurn={onTurn} />}
                        <Button data-autofocus className="max-sm:h-11" onClick={onClose}>
                            Close
                        </Button>
                    </div>
                </>
            )}
        </Dialog>
    );
}

function Compared({ file: { why, says } }: { file: RefusedFile }) {
    const said = kindOf(says);
    const Said = saysArt[said.kind];
    const Is = isArt[why];
    // A file that says itself what it is has nothing to compare.
    const open = why === 'server_file' || (why === 'script' && said.kind === 'script');
    return (
        <div className={cn('relative grid gap-3', !open && 'grid-cols-2')}>
            {!open && (
                <>
                    <Tile label="It says" name={said.name}>
                        <Said height={114} className="h-[84px] w-auto sm:h-[114px]" />
                    </Tile>
                    <span
                        aria-hidden="true"
                        className="absolute top-[62px] left-1/2 grid size-8 -translate-1/2 place-items-center rounded-lg border border-danger-line bg-overlay text-danger-fg sm:top-[74px]"
                    >
                        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor">
                            <path strokeWidth="1.75" strokeLinecap="round" d="M3 6h10M3 10h10M10.5 2.5l-5 11" />
                        </svg>
                    </span>
                </>
            )}
            <Tile label="It is" name={refusalOf[why].is} bad>
                <Is height={114} className="h-[84px] w-auto sm:h-[114px]" />
            </Tile>
        </div>
    );
}

function Tile({ label, name, bad, children }: { label: string; name: string; bad?: boolean; children: ReactNode }) {
    return (
        <div
            className={cn(
                'flex min-w-0 flex-col items-center rounded-xl border px-3 pt-5 pb-4 text-center sm:pt-6',
                bad ? 'border-danger-line' : 'border-line',
            )}
        >
            {children}
            <span className="mt-4 text-[12.5px] leading-[18px] text-fg-muted">{label}</span>
            <span className="text-[13.5px] leading-5 font-semibold text-balance [overflow-wrap:anywhere]">{name}</span>
        </div>
    );
}

const Known = ({
    name,
    mono,
    wide,
    children,
}: {
    name: string;
    mono?: boolean;
    wide?: boolean;
    children: ReactNode;
}) => (
    <div
        className={cn(
            'flex min-w-0 items-baseline justify-between gap-4 border-b border-line-muted py-2',
            wide && 'sm:col-span-2',
        )}
    >
        <dt className="shrink-0 text-fg-muted">{name}</dt>
        <dd className={cn('min-w-0 text-right [overflow-wrap:anywhere]', mono && 'font-mono')}>{children}</dd>
    </div>
);

const Fact = ({ mark, children }: { mark: ReactNode; children: ReactNode }) => (
    <li className="grid grid-cols-[16px_minmax(0,1fr)] gap-2.5 text-pretty">
        <span className="grid h-[18px] place-items-center text-fg-muted">{mark}</span>
        <span>{children}</span>
    </li>
);

function Ask({
    file,
    allowed,
    onAllow,
}: {
    file: RefusedFile;
    allowed: SiteProtection['allowed'];
    onAllow?: (allow: ProtectionAllow) => void;
}) {
    const { allow, path, why } = file;
    const not = whyNotAllowed(file, allowed);
    if (not) return <p className="border-t border-line pt-3.5 text-[12.5px] leading-[18px] text-fg-2">{not}</p>;
    if (!allow || !onAllow) return null;
    return (
        <div className="flex items-center gap-4 border-t border-line pt-3.5">
            <div className="min-w-0 flex-1">
                <h3 className="text-[13px] leading-5 font-medium">
                    {why === 'no_picture' ? 'Must this page take such files?' : 'Must this page take PHP files?'}
                </h3>
                <p className="text-[12px] leading-4 text-pretty text-fg-muted">
                    {isLivewire(path)
                        ? 'Livewire sends the files of all forms to this page.'
                        : 'Such as a page where your own team sends code.'}
                </p>
            </div>
            <Button size="sm" variant="default" aria-haspopup="dialog" onClick={() => onAllow(allow)}>
                Allow here
            </Button>
        </div>
    );
}

function Turn({ files, count, at, onTurn }: LookedAt & { onTurn: (at: number) => void }) {
    const step = (to: number, name: string, Glyph: typeof ChevronLeft) => (
        <button
            type="button"
            aria-label={name}
            disabled={to < 0 || to >= files.length}
            onClick={() => onTurn(to)}
            className="ui-press grid size-8 place-items-center rounded-md border border-line-strong/70 text-fg-2 hover:bg-hover hover:text-fg disabled:opacity-45 pointer-coarse:size-9"
        >
            <Glyph size={16} aria-hidden="true" />
        </button>
    );
    return (
        <div className="flex items-center gap-2 max-sm:justify-between sm:mr-auto">
            {step(at - 1, 'Newer file', ChevronLeft)}
            <p aria-live="polite" className="num text-[12px] leading-4 text-fg-muted sm:order-last">
                {count > files.length
                    ? `${formatNumber(at + 1)} of the newest ${formatNumber(files.length)}`
                    : `${formatNumber(at + 1)} of ${formatNumber(files.length)}, newest first`}
            </p>
            {step(at + 1, 'Older file', ChevronRight)}
        </div>
    );
}
