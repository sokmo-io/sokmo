import type { ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { maybePrivate, soundsSecret } from '@/lib/envSecrets';
import { formatNumber } from '@/lib/format';
import type { EnvKey, SiteDetail } from '@/types/models';

/** Vite writes the values of these keys into the JavaScript at the build. */
const isForBrowser = (name: string) => name.startsWith('VITE_');

/** Under the name of a key in the list. */
export function BrowserMark({ entry: { key, type } }: { entry: EnvKey }) {
    if (!isForBrowser(key)) return null;
    const secret = maybePrivate(key, type);
    return (
        <span className="mt-0.5 block font-sans">
            <Badge tone={secret ? 'warn' : 'neutral'} className="text-[11px] whitespace-normal">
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

interface NextBuildProps {
    site: SiteDetail;
    keys: EnvKey[];
    /** The keys that changed after the live release was built. A removed one has the type from before. */
    changed: EnvKey[];
}

/** A restart does not bring these values to the browser. Says what does, for the way this site is built. */
export function NextBuild({ site, keys, changed: all }: NextBuildProps) {
    const types = new Map(keys.map(({ key, type }) => [key, type]));
    // The mark warns about a private key that is still here. It has no place in a build file either.
    const isPrivate = ({ key, type }: EnvKey) => maybePrivate(key, types.get(key) ?? type);
    const changed = all.filter((entry) => !isPrivate(entry)).map(({ key }) => key);
    const kept = changed.filter((name) => types.has(name));
    const removed = changed.filter((name) => !types.has(name));
    const exposed = all.filter((entry) => !types.has(entry.key) && isPrivate(entry)).map(({ key }) => key);
    const one = changed.length === 1;
    const them = exposed.length === 1 ? 'it' : 'them';
    const onServer = site.builds_on === 'server';
    const github = !onServer && site.repository && (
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
                    actions={changed.length === 0 && github}
                >
                    <p className="prose-width">
                        {onServer ? `Build the JavaScript without ${them}` : `Take ${them} out of the build file`} and
                        deploy again. Visitors may have read {them}, so make {them === 'it' ? 'a new one' : 'new ones'}{' '}
                        where you got {them}.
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
                        github && (
                            <>
                                {kept.length > 0 && (
                                    <CopyButton size="sm" label="Copy the lines" value={buildFileLines(kept)} />
                                )}
                                {github}
                            </>
                        )
                    }
                >
                    {onServer ? (
                        <p className="prose-width">
                            This server builds no JavaScript. Change {one ? 'it' : <Names of={changed} />} where you run{' '}
                            <Code>npm run build</Code>, and push the new files.
                        </p>
                    ) : (
                        <p className="prose-width">
                            The build at GitHub does not see this page.{' '}
                            {kept.length > 0 && (
                                <>
                                    Put {one ? 'it' : <Names of={kept} />} into the build file, at the step that builds
                                    the JavaScript.{' '}
                                </>
                            )}
                            {removed.length > 0 && (
                                <>Take {one ? 'it' : <Names of={removed} />} out of the build file. </>
                            )}
                            {one
                                ? `The next build ${kept.length > 0 ? 'brings it to' : 'takes it out of'} the browser.`
                                : 'The next build brings the change to the browser.'}
                        </p>
                    )}
                </Banner>
            )}
        </>
    );
}
