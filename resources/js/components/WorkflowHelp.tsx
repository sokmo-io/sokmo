import { useMemo, useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { ChevronRight } from '@/components/icons';
import { PartMark, partName } from '@/components/icons/Chips';
import { useRoomy } from '@/hooks/useWide';
import { BUILD_FILE, buildFileFor, newFileOnGitHub, yamlTokens, type BuildFile } from '@/lib/buildFile';
import { cn } from '@/lib/cn';
import type { PackageManager } from '@/lib/findings';
import type { Runtime } from '@/types/models';

/** The file in its colours, closed at first on a phone. Copy works without opening it. */
function CodeFile({ name, text }: { name: string; text: string }) {
    const roomy = useRoomy();
    const [open, setOpen] = useState(roomy);
    const lines = useMemo(() => text.trimEnd().split('\n').map(yamlTokens), [text]);
    return (
        <div className="overflow-hidden rounded-lg border border-line bg-code">
            <div className="flex items-center gap-2 py-1.5 pr-1.5 pl-1.5">
                <button
                    type="button"
                    aria-expanded={open}
                    aria-controls="build-file"
                    onClick={() => setOpen(!open)}
                    className="flex min-h-8 min-w-0 flex-1 items-center gap-1.5 rounded-md px-1.5 text-left font-mono text-[11.5px] text-fg-2 hover:text-fg pointer-coarse:min-h-9"
                >
                    <ChevronRight
                        size={14}
                        aria-hidden="true"
                        className={cn('ui-chevron shrink-0', open && 'rotate-90')}
                    />
                    <span title={name} className="-my-1 truncate py-1">
                        {name.split('/').at(-1)}
                    </span>
                </button>
                <CopyButton value={text} aria-label={`Copy ${name.split('/').at(-1)}`} />
            </div>
            {open && (
                <pre
                    id="build-file"
                    tabIndex={0}
                    aria-label={name}
                    className="max-h-96 overflow-auto overscroll-contain border-t border-code-line px-3 py-2.5 font-mono text-[11.5px] leading-[1.6] text-code-fg max-sm:max-h-72"
                >
                    {lines.map((tokens, line) => (
                        <span key={line}>
                            {line > 0 && '\n'}
                            {tokens.map(({ text: part, tone }, index) => (
                                <span key={index} className={tone}>
                                    {part}
                                </span>
                            ))}
                        </span>
                    ))}
                </pre>
            )}
        </div>
    );
}

interface WorkflowHelpProps {
    repository: string;
    branch: string;
    runtime: Runtime;
    binary_name: string;
    /** Only for Laravel PHP. */
    php_version?: string | null;
    /** What the frontend is built with. Null: there is nothing to build. */
    packages?: PackageManager | null;
    files?: BuildFile[];
    /** Reads the repository again. */
    again: () => void;
    busy?: boolean;
}

/** The build workflow that a repository still needs, written for its app. */
export function WorkflowHelp({ repository, branch, packages, files, again, busy, ...form }: WorkflowHelpProps) {
    const file = buildFileFor(files, form);
    const github = newFileOnGitHub(repository, branch, file);
    const parts = [
        { part: form.runtime, name: partName(form.runtime) + (form.runtime === 'php' ? ` ${form.php_version}` : '') },
        ...(packages && file.includes('NPM_BUILD_SCRIPT') ? [{ part: packages, name: partName(packages) }] : []),
    ];
    return (
        <Card as="section" aria-labelledby="workflow-title">
            <CardHeader id="workflow-title" icon="github" title="Add the build file" />
            <div className="flex min-w-0 flex-col gap-3 border-t border-line p-4 pt-3 text-[12.5px] leading-relaxed text-fg-muted max-sm:text-[13px]">
                <p>
                    GitHub builds your app with this file, and Sokmo deploys the result. You can create the site first.
                </p>
                {file ? (
                    <>
                        <p className="flex flex-wrap items-center gap-x-3.5 gap-y-1 text-fg-2">
                            <span className="text-fg-muted">Written for</span>
                            {parts.map(({ part, name }) => (
                                <span key={part} className="inline-flex items-center gap-1.5">
                                    <PartMark part={part} size={15} />
                                    {name}
                                </span>
                            ))}
                        </p>
                        <CodeFile name={BUILD_FILE} text={file} />
                        <p>
                            {github.filled
                                ? 'GitHub opens with the file filled in. Commit it there, or start a pull request.'
                                : 'Copy the file first. GitHub opens a new file with the right name: paste it there.'}
                        </p>
                        <div className="flex flex-wrap items-center gap-2 max-sm:flex-col max-sm:items-stretch">
                            <Button external newTab variant="default" href={github.href}>
                                {github.filled ? 'Add it on GitHub' : 'Open GitHub'}
                            </Button>
                            <Button variant="invisible" loading={busy} loadingText="Checking" onClick={again}>
                                I added it
                            </Button>
                        </div>
                    </>
                ) : (
                    <p>
                        {/^[a-zA-Z0-9._/-]{1,200}$/.test(branch)
                            ? `Check the ${form.runtime === 'php' ? 'PHP version' : 'binary name'} to get the file.`
                            : 'The name of this branch has characters that the file cannot hold. Choose another branch.'}
                    </p>
                )}
            </div>
        </Card>
    );
}
