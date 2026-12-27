import { useCallback, useEffect, useRef, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { useLookup } from '@/components/SiteSource';
import type { StepState } from '@/components/Steps';
import { newFileOnGitHub } from '@/lib/buildFile';

/** How far a site is on the way to its first build on GitHub, as `GET /sites/{site}/first-build` says it. */
export interface FirstBuild {
    state:
        | 'no_file'
        | 'other_file'
        | 'other_branch'
        | 'no_run'
        | 'running'
        | 'failed'
        | 'stopped'
        | 'empty'
        | 'gone'
        | 'built';
    repository: string;
    branch: string;
    file: string | null;
    run: string | null;
    build_file: string | null;
}

/** People come back from GitHub. Whoever only changes the window does not ask it each time. */
const PAUSE = 10_000;

/** Asks once, when a person comes back and when they ask again. Never on a timer. `null`: its server builds the site. */
export function useFirstBuild(site: string | null) {
    const { data, error, loading, retry } = useLookup<FirstBuild | null>(site && `/sites/${site}/first-build`);
    const asked = useRef(0);
    const again = useCallback(() => {
        asked.current = Date.now();
        retry();
    }, [retry]);
    const open = Boolean(site) && data !== null && data?.state !== 'built';
    useEffect(() => {
        if (!open) return;
        asked.current ||= Date.now();
        const back = () => Date.now() - asked.current > PAUSE && again();
        window.addEventListener('focus', back);
        return () => window.removeEventListener('focus', back);
    }, [open, again]);
    return { build: error ? undefined : data, error, loading, again };
}

type Look = ReturnType<typeof useFirstBuild>;

export function buildStep({ build }: Look): StepState {
    const state = build === null ? 'built' : build?.state;
    return state === 'built' ? 'ok' : state === 'running' || state === 'failed' ? state : 'pending';
}

/** What GitHub has, in a sentence. */
export function BuildFound({ build, error, canManage }: Look & { canManage: boolean }) {
    if (error) {
        if (!noAccess(error)) return 'GitHub does not answer at the moment. You can go on with the other steps.';
        return `Sokmo can’t read the repository. ${canManage ? 'Check' : 'Ask an owner or admin to check'} the GitHub connection of your team.`;
    }
    if (build === null) return 'The server of this site builds it now, so it needs no file on GitHub.';
    if (!build) return 'Asking GitHub…';
    const branch = <Name>{build.branch}</Name>;
    const file = <Name>{build.file}</Name>;
    switch (build.state) {
        case 'no_file':
            return (
                <>
                    {branch} has no build file yet. GitHub builds your app with it, and Sokmo deploys the result.
                    {!build.build_file
                        ? ' The name of the branch or of the program can’t stand in the file. Change it under Settings.'
                        : !added(build).filled && ' Copy the file first, then paste it on GitHub.'}
                </>
            );
        case 'other_file':
            return (
                <>
                    {file} on {branch} is there, but it makes no build for Sokmo.
                    {build.build_file
                        ? ' Copy the file, then put it in place of the old text on GitHub.'
                        : ' The name of the branch or of the program can’t stand in the file. Change it under Settings.'}
                </>
            );
        case 'other_branch':
            return (
                <>
                    A push to {branch} does not start {file}. In that file, on this branch, put{' '}
                    <Name>{`branches: [${build.branch}]`}</Name> under <Name>push:</Name>
                </>
            );
        case 'no_run':
            return (
                <>
                    {file} is there, but GitHub has not built {branch} yet. Push a commit, or start it on GitHub.
                </>
            );
        case 'running':
            return <>GitHub is building {branch} now. Sokmo deploys the result by itself.</>;
        case 'failed':
            return <>The build of {branch} failed on GitHub. The run says why.</>;
        case 'stopped':
            return <>The last run of {branch} was stopped before it made a build.</>;
        case 'empty':
            return (
                <>The last run of {branch} ended well, but GitHub has no build of it to deploy. Start it again there.</>
            );
        case 'gone':
            return (
                <>
                    The last build is of a commit that {branch} has no more. Push a commit, or start {file} on GitHub.
                </>
            );
        case 'built':
            return <>GitHub has a build of {branch}.</>;
    }
}

/** What a person can do about it. */
export function BuildActions({ build, error, loading, again, canManage }: Look & { canManage: boolean }) {
    if (build?.state === 'built' || (!build && !error)) return null;
    return (
        <>
            {canManage && error && noAccess(error) && (
                <Button size="sm" variant="default" href="/github">
                    GitHub connection
                </Button>
            )}
            {build && <OnGitHub build={build} />}
            <Button size="sm" variant={error ? 'default' : 'invisible'} loading={loading} onClick={again}>
                {build?.state === 'no_file' ? 'I added it' : 'Check again'}
            </Button>
        </>
    );
}

function OnGitHub({ build }: { build: FirstBuild }) {
    const { state, repository, branch, file, run, build_file } = build;
    if (state === 'no_file') {
        if (!build_file) return null;
        const github = added(build);
        return (
            <>
                {!github.filled && <CopyButton size="sm" value={build_file} label="Copy the file" />}
                <Link href={github.href}>{github.filled ? 'Add it on GitHub' : 'Open GitHub'}</Link>
            </>
        );
    }
    const page = (...parts: string[]) =>
        `https://github.com/${[...repository.split('/'), ...parts].map(encodeURIComponent).join('/')}`;
    const edit = page('edit', ...branch.split('/'), '.github', 'workflows', file ?? '');
    if (state === 'other_file') {
        return (
            <>
                {build_file && <CopyButton size="sm" value={build_file} label="Copy the file" />}
                <Link href={edit}>Edit on GitHub</Link>
            </>
        );
    }
    if (run) return <Link href={run}>Open the run</Link>;
    return state === 'other_branch' ? (
        <Link href={edit}>Edit on GitHub</Link>
    ) : (
        <Link href={page('actions', 'workflows', file ?? '')}>Open GitHub</Link>
    );
}

const added = ({ repository, branch, build_file }: FirstBuild) => newFileOnGitHub(repository, branch, build_file ?? '');

const noAccess = (status: number) => status === 404 || status === 409;

function Link({ href, children }: { href: string; children: ReactNode }) {
    return (
        <Button size="sm" variant="default" external newTab href={href}>
            {children}
        </Button>
    );
}

function Name({ children }: { children: ReactNode }) {
    return <code className="text-fg [overflow-wrap:anywhere]">{children}</code>;
}

/** Under the message that there is nothing to deploy: what is missing on GitHub. */
export function MissingBuild({ site, canManage, review }: { site: string; canManage: boolean; review: () => void }) {
    const look = { ...useFirstBuild(site), canManage };
    return (
        <div role="status">
            <Banner
                actions={
                    look.build === null || look.build?.state === 'built' ? (
                        <Button size="sm" variant="default" onClick={review}>
                            Look again
                        </Button>
                    ) : (
                        <BuildActions {...look} />
                    )
                }
            >
                <BuildFound {...look} />
            </Banner>
        </div>
    );
}
