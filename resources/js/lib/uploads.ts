import type { ProtectionAllowed, ProtectionFiles, RefusedFile, SiteProtection } from '@/types/models';

type Why = RefusedFile['why'];

const PHOTOS = /^(jpe?g|jpe|jfif|png|gif|webp|avif|bmp|ico|hei[cf])$/;
const DOCUMENTS = /^(pdf|docx?|xlsx?|pptx?|csv|txt)$/;
const PAGES = /^(x?html?|xht|shtml)$/;
const SCRIPTS = /^(php\d?|phps|phtml|pht|phar)$/;

export type FileKind = 'photo' | 'document' | 'drawing' | 'page' | 'script' | 'unknown';

/** What the name of a file says that it is. Sokmo keeps only the ending of the name. */
export function kindOf(says: string): { kind: FileKind; name: string } {
    const ending = says.toUpperCase();
    if (says === '') return { kind: 'unknown', name: 'No ending' };
    if (says === 'other') return { kind: 'unknown', name: 'An ending that Sokmo does not know' };
    if (PHOTOS.test(says)) return { kind: 'photo', name: `Photo, ${ending}` };
    if (DOCUMENTS.test(says)) return { kind: 'document', name: `Document, ${ending}` };
    if (/^svgz?$/.test(says)) return { kind: 'drawing', name: `Drawing, ${ending}` };
    if (PAGES.test(says)) return { kind: 'page', name: `Web page, ${ending}` };
    if (SCRIPTS.test(says)) return { kind: 'script', name: `Script, ${ending}` };
    return { kind: 'unknown', name: `File, ${ending}` };
}

export const refusalOf: Record<Why, { title: string; is: string; reason: string }> = {
    script: { title: 'This file is a script', is: 'PHP script', reason: 'By its name, it is a script.' },
    code_in_picture: {
        title: 'This photo has code in it',
        is: 'Photo with PHP code',
        reason: 'A photo with PHP code in it.',
    },
    no_picture: {
        title: 'This file is not a photo',
        is: 'Not a photo',
        reason: 'Said to be a photo. It is not one.',
    },
    server_file: {
        title: 'This file changes how a server works',
        is: 'Settings file',
        reason: 'It changes how a server works.',
    },
};

export const ALL_KINDS = 'Scripts and false photos';

/** One reason for all of them, when the server named each file and all have the same. */
export function reasonOf(files: RefusedFile[], count: number): string {
    const [first] = files;
    const same = first && files.length >= count && files.every(({ why }) => why === first.why);
    return same ? refusalOf[first.why].reason : `${ALL_KINDS}.`;
}

/** Whether somebody looks at files before the app gets them. */
export const looksAtFiles = ({ uploads: { on, arrive } }: SiteProtection) => on && arrive.on && !arrive.needs;

export interface FilesShown {
    sent: number;
    /** With the scripts in it while they open as before. */
    reached: number;
    /** Null while they open as before. */
    scripts: number | null;
    refused: number;
    unchecked: number;
}

/** Each file is in one of these numbers, so together they are the files that were sent. */
export function filesShown(
    { mode, uploads }: SiteProtection,
    { reached, scripts, unchecked }: ProtectionFiles,
    refused: number,
): FilesShown {
    const apart = mode === 'on' && uploads.on && uploads.open.on;
    return {
        sent: reached + scripts + unchecked + refused,
        reached: apart ? reached : reached + scripts,
        scripts: apart ? scripts : null,
        refused,
        unchecked,
    };
}

/** What the check does with files here, for its switch. */
export function sayUploads({ mode, uploads: { on, arrive, open } }: SiteProtection): string {
    if (!on) return 'Files are not checked.';
    if (arrive.on && !arrive.needs)
        return `${mode === 'watch' ? 'Counts' : 'Refuses'} scripts, also when they pretend to be a photo.`;
    if (!open.on) return arrive.needs ? 'Files are not checked.' : 'Both parts are off.';
    const opens = `${mode === 'watch' ? 'With On, ' : ''}SVG and HTML files open without scripts.`;
    return arrive.needs === 'php' ? opens : `Files are not checked when they arrive. ${opens}`;
}

export const ARRIVE_NEEDS: Record<NonNullable<SiteProtection['uploads']['arrive']['needs']>, string> = {
    php: 'This check needs a PHP site.',
    own_prepend:
        'Your app loads a file of its own before each request (auto_prepend_file in public/.user.ini). PHP takes only one, so files are not checked when they arrive.',
    file: 'The server cannot write the file that checks them, so files are not checked when they arrive. It tries again every 5 minutes. Look at the free space on the server first.',
};

/** The check was asked for, and the server cannot do it now. */
export const checkFails = ({ mode, uploads: { on, arrive } }: SiteProtection) =>
    mode !== 'off' && on && arrive.on && arrive.needs === 'file';

/** Livewire sends the files of all its forms to one page. */
export const isLivewire = (path: string) => /(^|\/)livewire[^/]*\/upload-file$/.test(path);

/**
 * Whether an allowed page is this one, as PHP has it: `/import/*` is also `/import`, and a path that can mean another
 * page is never allowed.
 */
export function coversPage(allowed: string, path: string): boolean {
    if (!/^[\w/.~!$&'()*+,;=:@-]*$/.test(path) || /\/\.\.?(\/|$)/.test(path)) return false;
    const page = allowed.endsWith('/*') ? allowed.slice(0, -2) : null;
    return page === null ? path === allowed : path === page || path.startsWith(`${page}/`);
}

/** Why this page cannot be allowed from here. */
export function whyNotAllowed({ why, path, never, allow }: RefusedFile, allowed: ProtectionAllowed[]): string | null {
    if (allow) return null;
    if (why === 'server_file') return 'This can never be allowed, on any page.';
    const covers = ({ what, check, value }: ProtectionAllowed) => {
        if (what !== 'path' || check !== 'uploads' || value === null) return false;
        return coversPage(value, path);
    };
    if (!never && allowed.some(covers)) return 'This page is allowed now.';
    return path.includes('…')
        ? 'Sokmo knows only a part of this address, so it cannot allow the page.'
        : 'Sokmo cannot allow a page with this address.';
}
