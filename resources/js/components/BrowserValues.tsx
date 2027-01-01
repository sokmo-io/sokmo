import type { ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { Banner } from '@/components/FormAlert';
import { maybePrivate, soundsSecret } from '@/lib/envSecrets';
import { formatNumber } from '@/lib/format';
import type { EnvKey, LeftOut, SiteDetail } from '@/types/models';

/** Vite writes the values of these keys into the JavaScript at the build. */
const isForBrowser = (name: string) => name.startsWith('VITE_');

const notInTheBuild: Record<LeftOut, string> = {
    secret: 'Secret, so it is not in the build',
    name: 'Not in the build: use at most 100 letters, digits and _ in its name',
    size: 'Not in the build: it takes 100 values with 32 KB in all',
};

interface MarkProps {
    entry: EnvKey;
    /** The server of the site makes its JavaScript, with these values. */
    builtHere?: boolean;
    /** Why the server does not take this one. */
    leftOut?: LeftOut;
}

/** Under the name of a key in the list. */
export function BrowserMark({ entry: { key, type }, builtHere = false, leftOut }: MarkProps) {
    if (!isForBrowser(key)) return null;
    const secret = maybePrivate(key, type);
    if (builtHere) {
        const why = leftOut ?? (type === 'secret' ? 'secret' : undefined);
        return (
            <span className="mt-0.5 block font-sans">
                <Badge tone={secret && !why ? 'warn' : 'neutral'} className="text-[11px] whitespace-normal!">
                    {why ? notInTheBuild[why] : 'In the build, every visitor can read it'}
                </Badge>
            </span>
        );
    }
    return (
        <span className="mt-0.5 block font-sans">
            <Badge tone={secret ? 'warn' : 'neutral'} className="text-[11px] whitespace-normal!">
                {secret
                    ? 'Everybody can read it if it is in a build'
                    : soundsSecret(key)
                      ? 'Used at the build, meant to be public'
                      : 'Used at the build'}
            </Badge>
        </span>
    );
}

/** How many names stand in a sentence before it counts the rest. */
const SHOWN = 8;

const Code = ({ children }: { children: ReactNode }) => (
    <code className="font-mono text-[11.5px] [overflow-wrap:anywhere]">{children}</code>
);

function Names({ of }: { of: string[] }) {
    const more = of.length - SHOWN;
    return (
        <>
            <Code>{of.slice(0, SHOWN).join(', ')}</Code>
            {more > 0 && ` and ${formatNumber(more)} more`}
        </>
    );
}

/** The lines for the step in the build file, without a value. They stand as deep as its `run:`. */
export function buildFileLines(names: string[]): string {
    const indent = ' '.repeat(14);
    return [`${indent}env:`, ...names.map((name) => `${indent}    ${name}: ''`), ''].join('\n');
}

const workflowsOnGitHub = (repository: string, branch: string) =>
    `https://github.com/${repository}/tree/${branch.split('/').map(encodeURIComponent).join('/')}/.github/workflows`;

/** Who writes the values into the JavaScript: this server, GitHub, or a person who pushes the built files. */
type Builder = 'here' | 'github' | 'person' | 'unknown';

function builderOf(site: SiteDetail): Builder {
    if (site.builds_on === 'unknown') return 'unknown';
    if (site.builds_frontend) return 'here';
    return site.builds_on === 'server' ? 'person' : 'github';
}

const leaveOut: Record<Builder, (them: string) => string> = {
    unknown: () => 'Update Sokmo to see where this site is built.',
    here: () => 'Deploy again.',
    github: (them) => `Take ${them} out of the build file and deploy again.`,
    person: (them) => `Build the JavaScript without ${them} and deploy again.`,
};

interface Changed {
    changed: string[];
    /** Of these, the ones that are still in the environment, and the others. */
    kept: string[];
    removed: string[];
}

function WhatToDo({ builder, changed, kept, removed }: Changed & { builder: Builder }) {
    const one = changed.length === 1;
    if (builder === 'unknown') return <p>Update Sokmo to see where this site is built.</p>;
    if (builder === 'here')
        return (
            <p className="prose-width">
                The JavaScript has the values from the build. A new build brings {one ? 'the change' : 'the changes'} to
                the browser. Every visitor can read a value that begins with <Code>VITE_</Code>.
            </p>
        );
    if (builder === 'person')
        return (
            <p className="prose-width">
                This server builds no JavaScript. Change {one ? 'it' : <Names of={changed} />} where you run{' '}
                <Code>npm run build</Code>, and push the new files.
            </p>
        );
    return (
        <p className="prose-width">
            The build at GitHub does not see this page.{' '}
            {kept.length > 0 && (
                <>
                    Put {one ? 'it' : <Names of={kept} />} into the build file, at the step that builds the
                    JavaScript.{' '}
                </>
            )}
            {removed.length > 0 && <>Take {one ? 'it' : <Names of={removed} />} out of the build file. </>}
            {one
                ? `The next build ${kept.length > 0 ? 'brings it to' : 'takes it out of'} the browser.`
                : 'The next build brings the change to the browser.'}
        </p>
    );
}

interface NextBuildProps {
    site: SiteDetail;
    keys: EnvKey[];
    /** The keys that changed after the live release was built. One that is gone or has another type has the one from before. */
    changed: EnvKey[];
    /** The keys that a build on the server does not take. The list says why. */
    leftOut?: Record<string, LeftOut>;
    /** Whether the reader can start a new build. */
    canDeploy?: boolean;
}

/** A restart does not bring these values to the browser. Says what does, for the way this site is built. */
export function NextBuild({ site, keys, changed: all, leftOut = {}, canDeploy = false }: NextBuildProps) {
    const types = new Map(keys.map(({ key, type }) => [key, type]));
    // The mark warns about a private key that is still here. It has no place in a build file either.
    const isPrivate = ({ key, type }: EnvKey) => maybePrivate(key, types.get(key) ?? type);
    const changed = all.filter((entry) => !isPrivate(entry) && !(entry.key in leftOut)).map(({ key }) => key);
    const kept = changed.filter((name) => types.has(name));
    const removed = changed.filter((name) => !types.has(name));
    const becameSecret = ({ key, type }: EnvKey) => type === 'config' && types.get(key) === 'secret';
    const exposed = all
        .filter((entry) => becameSecret(entry) || (!types.has(entry.key) && isPrivate(entry)))
        .map(({ key }) => key);
    const one = changed.length === 1;
    const them = exposed.length === 1 ? 'it' : 'them';
    const builder = builderOf(site);
    const github = builder === 'github' && site.repository && (
        <Button
            external
            newTab
            size="sm"
            variant="default"
            href={workflowsOnGitHub(site.repository, site.branch ?? 'main')}
        >
            Open GitHub
        </Button>
    );
    const deploy = canDeploy && builder === 'here' && (
        <Button size="sm" variant="default" onClick={() => previewDeploy(site.id)}>
            Deploy
        </Button>
    );
    return (
        <>
            {exposed.length > 0 && (
                <Banner
                    tone="warning"
                    title={
                        <>
                            <Names of={exposed} /> can still be in the live JavaScript
                        </>
                    }
                    actions={changed.length === 0 && (deploy || github)}
                >
                    <p className="prose-width">
                        {leaveOut[builder](them)} Visitors may have read {them}, so make{' '}
                        {them === 'it' ? 'a new one' : 'new ones'} where you got {them}.
                    </p>
                </Banner>
            )}
            {changed.length > 0 && (
                <Banner
                    title={
                        one ? (
                            <>
                                <Code>{changed[0]}</Code> changed after the live build
                            </>
                        ) : (
                            `${formatNumber(changed.length)} values for the browser changed after the live build`
                        )
                    }
                    actions={
                        deploy ||
                        (github && (
                            <>
                                {kept.length > 0 && (
                                    <CopyButton size="sm" label="Copy the lines" value={buildFileLines(kept)} />
                                )}
                                {github}
                            </>
                        ))
                    }
                >
                    <WhatToDo builder={builder} changed={changed} kept={kept} removed={removed} />
                </Banner>
            )}
        </>
    );
}
