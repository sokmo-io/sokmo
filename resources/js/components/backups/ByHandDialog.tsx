import { Link } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { PlainSummary } from '@/components/PlainSummary';
import { CommandBox } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { GuideLink } from '@/components/GuideLink';
import { useShown } from '@/components/Restore';
import { isDatabaseName, mysqlByHand, openPostgresCopy, postgresByHand, readBy } from '@/lib/backups';
import { repoDocs } from '@/lib/guides';
import type { Backup } from '@/types/models';

/** How a person restores a copy without the Restore button, such as after a server is lost. */
export function ByHandDialog({ backup, onClose }: { backup: Backup | null; onClose: () => void }) {
    const shown = useShown(backup);
    const postgres = shown?.program === 'postgresql';
    return (
        <Dialog
            open={backup !== null}
            onClose={onClose}
            closeButton
            size="lg"
            title="Restore by hand"
            description={
                postgres
                    ? shown.site_id !== null &&
                      'You type these commands on a server. The old database stays there until you delete it.'
                    : 'Steps 1 to 5 make a new database next to the old one, and change nothing you have.'
            }
        >
            {shown &&
                (shown.program === 'postgresql' ? (
                    <PostgresSteps key={`${shown.id}-${shown.site_id}`} backup={shown} />
                ) : (
                    <MysqlSteps backup={shown} program={shown.program} />
                ))}
        </Dialog>
    );
}

function Steps({ children }: { children: ReactNode }) {
    return (
        <ol className="flex list-decimal flex-col gap-4 pl-5 text-[12.5px] leading-relaxed text-fg-2 marker:text-fg-subtle [&>li>*+*]:mt-2">
            {children}
        </ol>
    );
}

const Code = ({ children }: { children: ReactNode }) => (
    <code className="font-mono text-[11px] [overflow-wrap:anywhere] text-fg">{children}</code>
);

const outside = { target: '_blank', rel: 'noopener noreferrer', className: 'tap-compact text-fg underline' } as const;

const Age = () => (
    <a href="https://age-encryption.org" {...outside}>
        age
    </a>
);

const Title = ({ children }: { children: ReactNode }) => (
    <h3 className="text-[13px] leading-5 font-medium text-fg">{children}</h3>
);

/** Before the first start: an app without its key cannot read what it encrypted. */
function AppKeyStep() {
    return (
        <li>
            <p>
                Is the site new? Give it the app key of the old site before its first deploy. Without that key, nobody
                can read encrypted data, such as two-factor secrets.{' '}
                <a href={repoDocs['app-key']} {...outside}>
                    Steps for the app key
                </a>
            </p>
        </li>
    );
}

function PostgresSteps({ backup }: { backup: Backup }) {
    const removed = backup.site_id === null;
    const [name, setName] = useState(removed ? '' : backup.database);
    const waiting = removed && !name;
    const database = waiting ? backup.database : name;
    const local = isDatabaseName(database) ? postgresByHand(backup.file_name, database) : null;
    const steps = waiting ? null : local;
    const open = local?.open ?? openPostgresCopy(backup.file_name, backup.database);
    return (
        <>
            <section className="flex flex-col gap-4">
                <Title>On a server of Sokmo</Title>
                <p className="text-[12.5px] leading-relaxed text-fg-2">
                    {removed ? 'This site was removed.' : 'Is the old server lost?'}{' '}
                    <Link href="/sites/create" className="tap-compact text-fg underline">
                        Create a new site
                    </Link>{' '}
                    {removed ? 'first. Then enter its database name here.' : 'on another server first.'}
                </p>
                <Field
                    label="Database of the site"
                    hint="Use the name on the site’s Database tab. The commands below use what you write."
                    error={
                        steps || waiting
                            ? undefined
                            : 'This name is invalid or reserved. Use the name on the Database tab.'
                    }
                >
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            mono
                            value={name}
                            onChange={(event) => setName(event.target.value.trim())}
                            autoCapitalize="none"
                            autoComplete="off"
                            autoCorrect="off"
                            spellCheck={false}
                        />
                    )}
                </Field>
                <Steps>
                    <AppKeyStep />
                    <li>
                        <p>
                            Download the backup, and get your backup key. Put both in the folder <Code>/root</Code> of
                            the server with the database. It needs {readBy(backup)} or newer.
                        </p>
                    </li>
                    <li>
                        <p>
                            Sign in to that server as <Code>root</Code>, and install <Age />. It opens the backup.
                        </p>
                        <CommandBox label="Copy the install command" value="apt install age" />
                    </li>
                    <li>
                        <p>Open the backup with your key.</p>
                        {open && <CommandBox label="Copy the open command" value={open} />}
                    </li>
                    {steps && (
                        <>
                            <li>
                                <p>Make a new database beside the one of the site, and restore into it.</p>
                                <p>
                                    If your database does not use UTF-8,{' '}
                                    <a href={repoDocs.encoding} {...outside}>
                                        change the command first
                                    </a>
                                    .
                                </p>
                                <CommandBox label="Copy the restore command" value={steps.restore} />
                                <p>
                                    Go on only if you see <Code>RESTORED</Code> at the end. Otherwise, do not switch.
                                </p>
                                <p>
                                    If there is a database with this name already, the command stops and changes
                                    nothing. Do not delete it.
                                </p>
                                <details key={name} className="group/plain space-y-2">
                                    <PlainSummary className="text-fg">
                                        If pg_restore failed, delete the unfinished copy and start again
                                    </PlainSummary>
                                    <p>
                                        Delete only the copy this attempt made. Never delete it after a switch. Run{' '}
                                        <Code>{steps.owners}</Code> and check that the owner of{' '}
                                        <Code>{steps.restored}</Code> is <Code>{name}</Code>. The next command deletes
                                        the copy for good.
                                    </p>
                                    <Code>{steps.removeUnfinished}</Code>
                                    <p>
                                        Fix the error and repeat this step. For “permission denied to create extension”,{' '}
                                        <a href={repoDocs.extension} {...outside}>
                                            add the extension first
                                        </a>
                                        .
                                    </p>
                                </details>
                            </li>
                            <li>
                                <p>
                                    Look at what came back. You see your tables, and the owner of each is{' '}
                                    <Code>{name}</Code>.
                                </p>
                                <CommandBox label="Copy the look command" value={steps.look} />
                            </li>
                            <li>
                                <p>
                                    Check on the Database tab that the app uses this database. Give the app the restored
                                    database. This stops the app’s access, changes the two names and lets the app in
                                    again. The old database is then called <Code>{steps.before}</Code>.
                                </p>
                                <CommandBox label="Copy the switch command" value={steps.switchOver} />
                                <p>
                                    If either rename fails, both names stay the same. If the switch says that{' '}
                                    <Code>{steps.before}</Code> already exists, stop. It may belong to another site. Run{' '}
                                    <Code>{steps.owners}</Code> to see who owns each database. Only treat{' '}
                                    <Code>{steps.before}</Code> as your old database if its owner is <Code>{name}</Code>
                                    , the login of this app.
                                </p>
                                <p>
                                    If the switch or the way back stops halfway, run <Code>{steps.login}</Code> to let
                                    the app in again.
                                </p>
                            </li>
                            <li>
                                <p>
                                    Deploy the site, so that newer migrations run. Then sign in and look at your newest
                                    records. If something is wrong, this brings the old database back:
                                </p>
                                <CommandBox label="Copy the way back" value={steps.goBack} />
                                <p>
                                    If a deploy ran after the switch, deploy again because the old database is missing
                                    those migrations.
                                </p>
                            </li>
                            <li>
                                <p>
                                    If all is well, delete <Code>{steps.dump}</Code> and the key file from the server.
                                    The dump is not encrypted. Delete the old database only if the switch ran without an{' '}
                                    <Code>ERROR</Code> and the owner of <Code>{steps.before}</Code> is{' '}
                                    <Code>{name}</Code>. <Code>{steps.remove}</Code> deletes it for good.
                                </p>
                            </li>
                        </>
                    )}
                </Steps>
            </section>
            <section className="flex flex-col gap-4 border-t border-line pt-4">
                <Title>On another computer</Title>
                <p className="text-[12.5px] leading-relaxed text-fg-2">
                    To look at the data without a site. The computer needs {readBy(backup)} or newer.
                </p>
                <Steps>
                    <li>
                        <p>
                            Install <Age />: <Code>brew install age</Code> on a Mac, <Code>apt install age</Code> on
                            Ubuntu. Put the backup and your backup key in one folder, and open the backup there.
                        </p>
                        {open && <CommandBox label="Copy to open it there" value={open} />}
                    </li>
                    {local && (
                        <li>
                            <p>Restore it into a new database.</p>
                            <CommandBox label="Copy to restore it there" value={local.elsewhere} />
                            <p>
                                Use the copy only if you see <Code>RESTORED</Code> at the end. Delete{' '}
                                <Code>{local.dump}</Code> when you no longer need it.
                            </p>
                        </li>
                    )}
                </Steps>
            </section>
        </>
    );
}

function MysqlSteps({ backup, program }: { backup: Backup; program: 'mysql' | 'mariadb' }) {
    const steps = mysqlByHand(program, backup.file_name, backup.database);
    return (
        <Steps>
            <li>
                <p>
                    Download the backup, and get your backup key. Put both in the folder <Code>/root</Code> of the
                    server with the database. It needs {readBy(backup)} or newer.
                </p>
                <p>
                    On your own computer, any folder will do. There, <Code>{program}</Code> needs a login that may make
                    databases.
                </p>
            </li>
            <li>
                <p>
                    Sign in to that server as <Code>root</Code>, and install <Age />. It opens the backup.
                </p>
                <CommandBox label="Copy the install command" value="apt install age" />
            </li>
            <li>
                <p>Open the backup with your key.</p>
                <CommandBox label="Copy the open command" value={steps.open} />
            </li>
            <li>
                <p>Make a new database and restore into it.</p>
                <CommandBox label="Copy the restore command" value={steps.restore} />
                <p>
                    If there is a database with this name already, the command stops and changes nothing. Write another
                    name in both places and run it again.
                </p>
            </li>
            <li>
                <p>Look at your newest records to check it.</p>
            </li>
            <AppKeyStep />
            <li>
                <p>
                    Put the data back under the name of the old database. If the app used the new one, Sokmo would go on
                    with backups of the old one.
                </p>
                <GuideLink to="data-back" />
                <p>
                    Delete <Code>restore.sql.gz</Code> after that: it is not encrypted.
                </p>
            </li>
        </Steps>
    );
}
