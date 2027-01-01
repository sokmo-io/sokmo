import { formatMib } from '@/lib/build';
import { formatList, shortSha } from '@/lib/format';
import type { BuildOffer, DeploymentBuild, SiteDetail } from '@/types/models';

/** Why there is no release, in one sentence. */
export function buildReason({ state, stopped_by, problem }: DeploymentBuild): string {
    if (state === 'stopped') return stopped_by ? `Stopped by ${stopped_by}.` : 'Somebody stopped this build.';
    return problem?.text ?? 'The build failed. The log says why.';
}

/** The body of `POST /deployments/{id}/build`, for what one press can put right. */
export function buildAgainWith(offer: BuildOffer | null): { memory_mib?: number; extension?: string } | null {
    switch (offer?.kind) {
        case 'memory':
            return { memory_mib: offer.memory_mib };
        case 'extension':
            return { extension: offer.id };
        case 'again':
            return {};
        default:
            return null;
    }
}

export interface Repair {
    title: string;
    text: string;
    /** The one button. */
    does:
        | { kind: 'build'; label: string; loading: string; body: { memory_mib?: number; extension?: string } }
        | { kind: 'settings'; label: string; tab: 'build' | 'php' }
        | { kind: 'log' }
        | null;
    /** Beside it: the build runs again without a change. */
    again?: boolean;
}

/** `file` asks for the version that does not exist, so Automatic would take the same one again. */
function nodeVersionText(file: string | null | undefined, inSettings: boolean, canManage: boolean): string {
    if (file) {
        if (!inSettings) return `${file} asks for it. Correct it there and push.`;
        const choose = canManage
            ? 'choose a version in the build settings and build again'
            : 'ask an owner or admin of the team to choose one';
        return `${file} asks for it. Correct it there and push, or ${choose}.`;
    }
    return canManage
        ? 'Automatic takes the newest one that fits your code. Save it, then build again.'
        : 'An owner or admin of the team can do this.';
}

/** The problems of a frontend that one step puts right. */
function frontendRepair(
    said: string | undefined,
    {
        server,
        file,
        inSettings,
        canDeploy,
        canManage,
    }: { server: string; file?: string | null; inSettings: boolean; canDeploy: boolean; canManage: boolean },
): Repair | null {
    switch (said) {
        case 'node_version':
            // An older commit had a frontend, and the site has none now.
            if (!inSettings && !file) return null;
            return {
                title: file ? 'Correct the Node.js version' : 'Choose another Node.js version',
                text: nodeVersionText(file, inSettings, canManage),
                does:
                    canManage && inSettings
                        ? { kind: 'settings', label: 'Open the build settings', tab: 'build' }
                        : { kind: 'log' },
                ...(inSettings && { again: canDeploy }),
            };
        case 'node_library':
            return {
                title: `Install one package on ${server}`,
                text: 'Run apt install libatomic1 there as root. Then build again.',
                does: canDeploy ? { kind: 'build', label: 'Build again', loading: 'Starting', body: {} } : null,
            };
        case 'frontend_lock_mismatch':
            return {
                title: 'Push a new lock file',
                text: 'Run npm install on your computer, or the same with your package manager. Commit the lock file and push: the next build starts by itself.',
                does: { kind: 'log' },
            };
        default:
            return null;
    }
}

const elsewhere: Record<Exclude<SiteDetail['builds_on'], 'server'>, Repair> = {
    unknown: { title: 'Where it is built · Unknown', text: 'Update Sokmo before building again.', does: null },
    github: {
        title: 'GitHub Actions builds this site now',
        text: 'A push starts a build there when the branch has a workflow file.',
        does: { kind: 'log' },
    },
};

/** What to do about a build that made no release. */
export function buildRepair({
    build,
    sha,
    site,
    canDeploy,
    canManage,
}: {
    build: DeploymentBuild;
    sha: string;
    site: Pick<SiteDetail, 'server_name' | 'builds_on' | 'builds_frontend'>;
    canDeploy: boolean;
    canManage: boolean;
}): Repair {
    if (site.builds_on !== 'server') return elsewhere[site.builds_on];
    const { offer, problem, state } = build;
    const server = site.server_name ?? 'the server';
    const short = shortSha(sha);
    const body = buildAgainWith(offer);
    const asks = 'An owner or admin of the team can do this.';
    if (offer?.kind === 'memory') {
        const size = formatMib(offer.memory_mib);
        return {
            title: `Give builds of this site ${size}`,
            text: !canManage
                ? asks
                : offer.from_disk_mib
                  ? 'The extra part comes from the disk, so your sites keep their memory. Such a build takes a little longer.'
                  : 'It is the most that a build of this site may use, and only while it runs.',
            does: canManage
                ? { kind: 'build', label: `Allow ${size} and build again`, loading: 'Starting', body: body! }
                : null,
        };
    }
    if (offer?.kind === 'extension') {
        return {
            title: `Add the PHP extension ${offer.name}`,
            text: canManage
                ? `Sokmo installs it on ${server} and turns it on for this site. Then it builds ${short} again.`
                : asks,
            does: canManage
                ? { kind: 'build', label: `Add ${offer.name} and build again`, loading: 'Starting', body: body! }
                : null,
        };
    }
    if (offer?.kind === 'token') {
        return {
            title: 'Give this site the sign-in',
            text: canManage ? 'It is saved with the build settings of this site. Then build again.' : asks,
            does: canManage ? { kind: 'settings', label: 'Add the sign-in', tab: 'build' } : null,
            again: canDeploy,
        };
    }
    if (offer?.kind === 'github') {
        return {
            title: 'Build it with GitHub Actions',
            text: canManage
                ? `GitHub builds after each push, and ${server} only gets the result. Your repository needs a build file for it.`
                : asks,
            does: canManage ? { kind: 'settings', label: 'Open the build settings', tab: 'build' } : null,
        };
    }
    const known = frontendRepair(problem?.said, {
        server,
        file: build.node_file,
        inSettings: Boolean(site.builds_frontend),
        canDeploy,
        canManage,
    });
    if (known) return known;
    if (problem?.code === 'php') {
        return {
            title: 'Choose a PHP version that fits',
            text: canManage
                ? 'Change it for this site, then build again. Or allow this version in the code and push.'
                : 'An owner or admin of the team can change it. Or allow this version in the code and push.',
            does: canManage ? { kind: 'settings', label: 'Open PHP', tab: 'php' } : { kind: 'log' },
            again: canDeploy,
        };
    }
    if (problem?.code === 'command') {
        return {
            title: 'Look at the error, then push again',
            text: 'The next push starts a new build by itself.',
            does: { kind: 'log' },
            again: canDeploy,
        };
    }
    if (offer?.kind === 'again' || state === 'stopped') {
        return {
            title: `Build ${short} again`,
            text: 'Sokmo takes the same commit and starts from the beginning.',
            does: canDeploy ? { kind: 'build', label: 'Build again', loading: 'Starting', body: {} } : null,
        };
    }
    const missing = problem?.missing ?? [];
    return {
        title: 'Put it right in the code, then push',
        text:
            missing.length > 0
                ? `Sokmo does not offer ${formatList(missing)}.`
                : 'The next push starts a new build by itself.',
        does: { kind: 'log' },
    };
}
