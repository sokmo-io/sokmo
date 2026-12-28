import type { PackageManager } from '@/lib/findings';
import type { SiteFrontend } from '@/types/models';

/** A frontend that Sokmo read. */
export type FoundFrontend = Extract<SiteFrontend, { state: 'found' }>;

/** What somebody chose. Null follows the code, also for a command. */
export interface FrontendDraft {
    node: string | null;
    manager: PackageManager | null;
    install: string | null;
    build: string | null;
}

export type FrontendChanges = Partial<
    Record<'node' | 'package_manager' | 'frontend_install' | 'frontend_build', string | null>
>;

const fields = {
    node: 'node',
    manager: 'package_manager',
    install: 'frontend_install',
    build: 'frontend_build',
} as const;
const names = Object.keys(fields) as (keyof FrontendDraft)[];

export const found = (frontend: SiteFrontend | null | undefined): FoundFrontend | null =>
    frontend?.state === 'found' ? frontend : null;

export function savedFrontend(frontend: SiteFrontend | null | undefined): FrontendDraft {
    const known = found(frontend);
    return {
        node: known?.node.choice ?? null,
        manager: known?.manager.choice ?? null,
        install: known?.install.value ?? null,
        build: known?.build.value ?? null,
    };
}

/** What the package manager does with this code, the chosen one or that of the code. */
export function managerOf(frontend: FoundFrontend, draft: FrontendDraft) {
    const name = draft.manager ?? frontend.manager.automatic;
    return frontend.managers.find((one) => one.name === name) ?? frontend.managers[0];
}

/** What Sokmo fills in is no choice, also when somebody types it. A saved command that nobody touched stays. */
function settled(frontend: FoundFrontend, draft: FrontendDraft, before: FrontendDraft): FrontendDraft {
    const usual = managerOf(frontend, draft);
    const own = (command: 'install' | 'build') => {
        if (draft[command] === before[command]) return before[command];
        const typed = draft[command]?.trim();
        return typed && typed !== usual[command] ? typed : null;
    };
    return { ...draft, install: own('install'), build: own('build') };
}

/** Only what is different goes to the panel. */
export function frontendChanges(frontend: SiteFrontend | null | undefined, draft: FrontendDraft): FrontendChanges {
    const known = found(frontend);
    if (!known) return {};
    const before = savedFrontend(known);
    const now = settled(known, draft, before);
    return Object.fromEntries(
        names.filter((name) => now[name] !== before[name]).map((name) => [fields[name], now[name]]),
    );
}

/** The settings were read again. What somebody changed stays. */
export function keptFrontend(
    draft: FrontendDraft,
    before: SiteFrontend | null | undefined,
    now: SiteFrontend | null | undefined,
): FrontendDraft {
    const old = savedFrontend(before);
    const saved = savedFrontend(now);
    const kept = names.filter((name) => draft[name] !== old[name]).map((name) => [name, draft[name]]);
    return found(now) ? { ...saved, ...Object.fromEntries(kept) } : saved;
}

/** Another package manager. A command of the one before would not run with it, so Sokmo fills in the new one. */
export function withManager(
    frontend: FoundFrontend,
    draft: FrontendDraft,
    manager: PackageManager | null,
): FrontendDraft {
    const before = managerOf(frontend, draft).name;
    const next = { ...draft, manager };
    if (managerOf(frontend, next).name === before) return next;
    const kept = (command: string | null) => (command?.trim().startsWith(`${before} `) ? null : command);
    return { ...next, install: kept(draft.install), build: kept(draft.build) };
}

/** Where the Node.js version comes from. */
export function nodeNote({ node }: FoundFrontend, draft: FrontendDraft): string {
    if (draft.node) return 'You chose it';
    if (!node.asked) return 'Newest long-term version';
    return node.unmet
        ? `Newest long-term version, because ${node.asked.file} asks for none that Sokmo knows`
        : `From ${node.asked.file}`;
}

export function managerNote({ manager }: FoundFrontend, draft: FrontendDraft): string {
    if (draft.manager) return 'You chose it';
    return manager.file ? `From ${manager.file}` : 'Your code names no other';
}

/** What "Automatic" means for this code. */
export function automaticNode({ node: { asked, automatic, unmet } }: FoundFrontend): string {
    if (!asked) return `Your code names no version, so it takes the newest long-term one, now ${automatic}.`;
    if (!asked.text)
        return `Sokmo cannot read the version in ${asked.file}, so it takes the newest long-term one, now ${automatic}.`;
    const asks = `${asked.file} asks for ${asked.text}`;
    if (unmet) return `${asks}. Sokmo found no version for it, so it takes the newest long-term one, now ${automatic}.`;
    if (asked.text.replace(/^v/, '') === automatic) return `Follows your code: ${asks}.`;
    // For a range, a version with three numbers is one that is surely in it.
    return automatic.includes('.')
        ? `Follows your code: ${asks}, so it takes exactly ${automatic}. Newer ones may not be in it.`
        : `Follows your code: ${asks}, so it takes ${automatic}.`;
}

export function automaticManager({ manager: { file } }: FoundFrontend, name: string): string {
    if (!file) return 'Your code has no lock file, so it takes npm.';
    return file === 'package.json'
        ? `Follows your code: package.json names ${name}.`
        : `Follows your code: ${file} belongs to ${name}.`;
}

export interface InstallHint {
    text: string;
    /** The command that one press puts there. */
    use?: string;
}

/** An install that can take other versions than the ones in the lock file, with nothing but options behind it. */
const LOOSE = /^(npm|pnpm|yarn|bun) (?:install|i)((?: --?[\w-]+(?:=[^\s;&|]+)?)*)$/;

/** One sentence under the command for the packages, when another one is better or a file is missing. */
export function installHint(frontend: FoundFrontend, draft: FrontendDraft): InstallHint | null {
    const { name, lock, writes, install } = managerOf(frontend, draft);
    const text = draft.install?.trim() || install;
    if (!lock) {
        if (text === 'npm ci')
            return { text: 'npm ci needs a package-lock.json, and your code has none.', use: 'npm install' };
        if (LOOSE.exec(text)?.[1] !== name) return null;
        const then = name === 'npm' ? 'Then Sokmo uses npm ci.' : 'Then every build takes the same ones.';
        return {
            text: `Each build can take newer packages. Run ${name} install on your computer and push ${writes}. ${then}`,
        };
    }
    const typed = LOOSE.exec(text);
    if (text === install || typed?.[1] !== name || /--(frozen-lockfile|immutable)\b/.test(text)) return null;
    // Without an exact version, both kinds of Yarn have the same command.
    if (install === `${name} install`) return null;
    return {
        text: `On a server, ${install} is safer: it takes the versions that you tested. ${name} install can take others.`,
        use: install + typed[2],
    };
}

/** What stands under the name of the first command. */
export function packagesAbout(frontend: FoundFrontend, draft: FrontendDraft): string {
    const { lock, writes } = managerOf(frontend, draft);
    if (lock) return `The exact versions in ${lock}.`;
    return frontend.managers.some((one) => one.lock) ? `Your code has no ${writes}.` : 'No lock file in your code.';
}
