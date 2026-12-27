import { useId, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { TextArea, ValidationMessage } from '@/components/Field';
import { Package } from '@/components/icons';
import { PartMark, partName } from '@/components/icons/Chips';
import { Custom, quietLink } from '@/components/php/Rows';
import {
    installHint,
    managerNote,
    managerOf,
    nodeNote,
    packagesAbout,
    withManager,
    type FoundFrontend,
    type FrontendDraft,
    type InstallHint,
} from '@/lib/buildFrontend';
import { cn } from '@/lib/cn';
import type { SiteFrontend } from '@/types/models';

import { ManagerDialog, NodeDialog } from './FrontendDialogs';

interface Props {
    draft: FrontendDraft;
    onChange: (draft: FrontendDraft) => void;
    errors: Record<string, string | undefined>;
    locked: boolean;
}

/** What builds the JavaScript of the app: what Sokmo found in the code, and what a person can choose. */
export function BuildFrontend({ frontend, ...props }: Props & { frontend: SiteFrontend }) {
    const library = frontend.state === 'found' ? frontend.library : null;
    return (
        <Card as="section" aria-labelledby="build-frontend-title">
            <CardHeader
                id="build-frontend-title"
                title="Frontend"
                icon={Package}
                beside
                description={
                    library ? (
                        <span className="flex items-center gap-1.5">
                            <PartMark part={library} size={14} />
                            {partName(library)}, found in your code
                        </span>
                    ) : (
                        frontend.state === 'found' && 'Found in your code'
                    )
                }
            />
            {frontend.state === 'found' ? (
                <Rows frontend={frontend} {...props} />
            ) : (
                <CardBody>
                    <p className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                        GitHub did not give package.json just now. The next build reads it, or open this page again in a
                        minute.
                    </p>
                </CardBody>
            )}
        </Card>
    );
}

function Rows({ frontend, draft, onChange, errors, locked }: Props & { frontend: FoundFrontend }) {
    const [asks, setAsks] = useState<'node' | 'manager'>();
    const close = () => setAsks(undefined);
    const manager = managerOf(frontend, draft);
    return (
        <>
            <div className="grid gap-px overflow-hidden rounded-b-inner border-t border-line-muted bg-line-muted xl:grid-cols-2">
                <Choice
                    name="Node.js"
                    about="Only for the build."
                    part="node"
                    value={draft.node ?? frontend.node.automatic}
                    note={nodeNote(frontend, draft)}
                    error={errors.node}
                    onChange={locked ? undefined : () => setAsks('node')}
                />
                <Choice
                    name="Package manager"
                    about="Gets the JavaScript packages."
                    part={manager.name}
                    value={partName(manager.name)}
                    note={managerNote(frontend, draft)}
                    error={errors.package_manager}
                    onChange={locked ? undefined : () => setAsks('manager')}
                />
                <Command
                    name="JavaScript packages"
                    about={packagesAbout(frontend, draft)}
                    value={draft.install}
                    suggestion={manager.install}
                    custom={frontend.install.custom}
                    hint={installHint(frontend, draft)}
                    error={errors.frontend_install}
                    locked={locked}
                    onChange={(install) => onChange({ ...draft, install })}
                />
                <Command
                    name="Build"
                    about="The build script of package.json."
                    value={draft.build}
                    suggestion={manager.build}
                    custom={frontend.build.custom}
                    error={errors.frontend_build}
                    locked={locked}
                    onChange={(build) => onChange({ ...draft, build })}
                />
            </div>
            <NodeDialog
                frontend={frontend}
                value={draft.node}
                onChange={(node) => onChange({ ...draft, node })}
                open={asks === 'node'}
                onClose={close}
            />
            <ManagerDialog
                frontend={frontend}
                value={draft.manager}
                onChange={(name) => onChange(withManager(frontend, draft, name))}
                open={asks === 'manager'}
                onClose={close}
            />
        </>
    );
}

const line =
    'grid grid-cols-[170px_minmax(0,1fr)] items-center gap-x-5 gap-y-2 bg-panel px-4 py-3.5 max-sm:grid-cols-1';
const small = 'text-[12px] leading-4 text-pretty text-fg-muted';

function Choice({
    name,
    about,
    part,
    value,
    note,
    error,
    onChange,
}: {
    name: string;
    about: string;
    part: string;
    value: string;
    note: string;
    error?: string;
    /** Missing for somebody who may not change it. */
    onChange?: () => void;
}) {
    return (
        <div className={line}>
            <div>
                <h3 className="text-[13px] leading-5 font-medium text-fg">{name}</h3>
                <p className={small}>{about}</p>
            </div>
            <div className="min-w-0">
                <div className="flex items-center gap-2.5">
                    <PartMark part={part} size={18} />
                    <p className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2 text-[13px] leading-5">
                        <b className="font-medium text-fg">{value}</b>
                        <span className="text-[12px] leading-4 text-fg-muted">{note}</span>
                    </p>
                    {onChange && (
                        <Button size="sm" variant="default" aria-haspopup="dialog" onClick={onChange}>
                            Change<span className="sr-only"> {name}</span>
                        </Button>
                    )}
                </div>
                {error && <ValidationMessage>{error}</ValidationMessage>}
            </div>
        </div>
    );
}

function Command({
    name,
    about,
    value,
    suggestion,
    custom,
    hint,
    error,
    locked,
    onChange,
}: {
    name: string;
    about: string;
    /** Null when nobody wrote one. */
    value: string | null;
    suggestion: string;
    /** The saved one is somebody's own. Only who may change it gets its text. */
    custom: boolean;
    hint?: InstallHint | null;
    error?: string;
    locked: boolean;
    onChange: (value: string | null) => void;
}) {
    const id = useId();
    const hidden = custom && locked && value === null;
    const back = !locked && !hint?.use && value !== null && value.trim() !== suggestion;
    const quiet = (label: ReactNode, text: string | null) => (
        <button type="button" className={quietLink} onClick={() => onChange(text)}>
            {label}
        </button>
    );
    return (
        <div className={line}>
            <div>
                <label
                    htmlFor={id}
                    className="flex flex-wrap items-center gap-x-2 text-[13px] leading-5 font-medium text-fg"
                >
                    <span className="whitespace-nowrap">{name}</span>
                    {custom && <Custom />}
                </label>
                <p id={`${id}-about`} className={small}>
                    {about}
                </p>
            </div>
            <div className="flex min-w-0 flex-col gap-1.5">
                <TextArea
                    id={id}
                    rows={1}
                    value={hidden ? '' : (value ?? suggestion)}
                    disabled={locked}
                    placeholder={hidden ? 'Only owners and admins see it' : suggestion}
                    autoCapitalize="none"
                    autoComplete="off"
                    spellCheck={false}
                    aria-describedby={cn(`${id}-about`, hint && `${id}-hint`, error && `${id}-error`)}
                    aria-invalid={Boolean(error) || undefined}
                    onChange={({ target }) => onChange(target.value)}
                    className="min-h-8! resize-none py-[5px]! pointer-coarse:min-h-11! [field-sizing:content] [overflow-wrap:anywhere]"
                />
                {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
                {hint && !hidden && (
                    <p id={`${id}-hint`} className={small}>
                        {hint.text} {hint.use && !locked && quiet(`Use ${hint.use}`, hint.use)}
                    </p>
                )}
                {back && (
                    <p className={cn(small, 'text-right pointer-coarse:pt-2.5')}>
                        {quiet(`Back to ${suggestion}`, null)}
                    </p>
                )}
            </div>
        </div>
    );
}
