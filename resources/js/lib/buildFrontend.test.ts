import { describe, expect, it } from 'vite-plus/test';

import type { ManagerCommands } from '@/types/models';

import {
    automaticManager,
    automaticNode,
    frontendChanges,
    installHint,
    keptFrontend,
    managerNote,
    managerOf,
    nodeNote,
    packagesAbout,
    savedFrontend,
    withManager,
    type FoundFrontend,
    type FrontendDraft,
} from './buildFrontend';

const npm = (lock: string | null = 'package-lock.json'): ManagerCommands => ({
    name: 'npm',
    lock,
    writes: 'package-lock.json',
    install: lock ? 'npm ci' : 'npm install',
    build: 'npm run build',
});
const pnpm = (lock: string | null = null): ManagerCommands => ({
    name: 'pnpm',
    lock,
    writes: 'pnpm-lock.yaml',
    install: lock ? 'pnpm install --frozen-lockfile' : 'pnpm install',
    build: 'pnpm run build',
});
const app = (more: Partial<FoundFrontend> = {}): FoundFrontend => ({
    state: 'found',
    library: 'react',
    node: { choice: null, automatic: '26', asked: null, lines: [] },
    manager: { choice: null, automatic: 'npm', file: 'package-lock.json' },
    managers: [npm(), pnpm()],
    install: { value: null, custom: false },
    build: { value: null, custom: false },
    ...more,
});
const nothing: FrontendDraft = { node: null, manager: null, install: null, build: null };

describe('where a value comes from', () => {
    it('names the file, the choice or the rule', () => {
        const asked = app({
            node: { choice: null, automatic: '24', asked: { text: 'v24', file: '.nvmrc' }, lines: [] },
        });
        expect(nodeNote(app(), nothing)).toBe('Newest long-term version');
        expect(nodeNote(asked, nothing)).toBe('From .nvmrc');
        expect(nodeNote(asked, { ...nothing, node: '22' })).toBe('You chose it');
        expect(managerNote(app(), nothing)).toBe('From package-lock.json');
        expect(managerNote(app(), { ...nothing, manager: 'bun' })).toBe('You chose it');
        const silent = app({ manager: { choice: null, automatic: 'npm', file: null }, managers: [npm(null), pnpm()] });
        expect(managerNote(silent, nothing)).toBe('Your code names no other');
        expect(automaticManager(silent, 'npm')).toBe('Your code has no lock file, so it takes npm.');
        expect(packagesAbout(silent, nothing)).toBe('No lock file in your code.');
        expect(packagesAbout(app(), { ...nothing, manager: 'pnpm' })).toBe('Your code has no pnpm-lock.yaml.');
    });

    it('says what a range becomes', () => {
        const range = app({
            node: { choice: null, automatic: '26', asked: { text: '>=22', file: 'package.json' }, lines: [] },
        });
        expect(automaticNode(range)).toBe('Follows your code: package.json asks for >=22, so it takes 26.');
        const exact = app({
            node: { choice: null, automatic: '24', asked: { text: 'v24', file: '.nvmrc' }, lines: [] },
        });
        expect(automaticNode(exact)).toBe('Follows your code: .nvmrc asks for v24.');
        expect(automaticNode(app())).toContain('newest long-term one, now 26.');
        const narrow = app({
            node: { choice: null, automatic: '24.11.0', asked: { text: '~24.11', file: '.nvmrc' }, lines: [] },
        });
        expect(automaticNode(narrow)).toBe(
            'Follows your code: .nvmrc asks for ~24.11, so it takes exactly 24.11.0. Newer ones may not be in it.',
        );
        const same = app({
            node: { choice: null, automatic: '24.11.1', asked: { text: 'v24.11.1', file: '.nvmrc' }, lines: [] },
        });
        expect(automaticNode(same)).toBe('Follows your code: .nvmrc asks for v24.11.1.');
    });

    it('does not say that the code asks for a version when it does not', () => {
        const odd = app({
            node: {
                choice: null,
                automatic: '26',
                asked: { text: 'lts/argon', file: '.nvmrc' },
                unmet: true,
                lines: [],
            },
        });
        expect(nodeNote(odd, nothing)).toBe('Newest long-term version, because .nvmrc asks for none that Sokmo knows');
        expect(automaticNode(odd)).toBe(
            '.nvmrc asks for lts/argon. Sokmo found no version for it, so it takes the newest long-term one, now 26.',
        );
        expect(nodeNote(odd, { ...nothing, node: '22' })).toBe('You chose it');
        // Too long, or not the text of a version: the panel keeps none of it.
        const unread = app({
            node: { choice: null, automatic: '26', asked: { text: '', file: '.nvmrc' }, unmet: true, lines: [] },
        });
        expect(automaticNode(unread)).toBe(
            'Sokmo cannot read the version in .nvmrc, so it takes the newest long-term one, now 26.',
        );
    });
});

describe('the changes', () => {
    it('sends null for what Sokmo fills in', () => {
        const own = app({ install: { value: 'npm install', custom: true } });
        expect(frontendChanges(own, savedFrontend(own))).toEqual({});
        expect(frontendChanges(own, { ...savedFrontend(own), install: ' npm ci ' })).toEqual({
            frontend_install: null,
        });
        expect(frontendChanges(app(), { node: '24', manager: 'pnpm', install: null, build: 'make js' })).toEqual({
            node: '24',
            package_manager: 'pnpm',
            frontend_build: 'make js',
        });
        // The code got a lock file after somebody wrote this, and nobody touched it here.
        const now_usual = app({ install: { value: 'npm ci', custom: true } });
        expect(frontendChanges(now_usual, savedFrontend(now_usual))).toEqual({});
        expect(frontendChanges(now_usual, { ...savedFrontend(now_usual), node: '24' })).toEqual({ node: '24' });
        // Typed in full, it still is the suggestion.
        expect(frontendChanges(app(), { ...nothing, install: 'npm ci', build: 'npm run build' })).toEqual({});
        expect(frontendChanges({ state: 'unread' }, { ...nothing, node: '24' })).toEqual({});
    });

    it('gives another package manager its own commands and keeps what fits both', () => {
        const draft = { ...nothing, install: 'npm install --no-audit', build: 'make js' };
        const next = withManager(app(), draft, 'pnpm');
        expect(next).toEqual({ ...nothing, manager: 'pnpm', build: 'make js' });
        expect(managerOf(app(), next).install).toBe('pnpm install');
        // Automatic is npm here already, so nothing is lost.
        expect(withManager(app(), draft, 'npm').install).toBe('npm install --no-audit');
    });

    it('keeps what somebody changed when the page is read again', () => {
        const now = app({ node: { choice: '22', automatic: '26', asked: null, lines: [] } });
        const draft = { ...nothing, build: 'make js' };
        expect(keptFrontend(draft, app(), now)).toEqual({ ...nothing, node: '22', build: 'make js' });
        expect(keptFrontend(draft, app(), null)).toEqual(nothing);
    });
});

describe('the sentence under the install command', () => {
    const hint = (install: string | null, frontend = app(), manager: FrontendDraft['manager'] = null) =>
        installHint(frontend, { ...nothing, manager, install });

    it('offers npm ci in the place of npm install, with its options', () => {
        expect(hint(null)).toBeNull();
        expect(hint('npm ci --legacy-peer-deps')).toBeNull();
        expect(hint('npm install')).toEqual({
            text: 'On a server, npm ci is safer: it takes the versions that you tested. npm install can take others.',
            use: 'npm ci',
        });
        expect(hint('npm i --legacy-peer-deps')?.use).toBe('npm ci --legacy-peer-deps');
        const locked = app({ managers: [npm(), pnpm('pnpm-lock.yaml')] });
        expect(hint('pnpm install', locked, 'pnpm')?.use).toBe('pnpm install --frozen-lockfile');
        expect(hint('pnpm install --frozen-lockfile --prod', locked, 'pnpm')).toBeNull();
    });

    it('says nothing about a command that it does not know', () => {
        for (const own of ['npm install && npm run prepare', 'npm install vite', 'make packages', 'yarn install'])
            expect(hint(own)).toBeNull();
    });

    it('says how to get a lock file', () => {
        const without = app({ managers: [npm(null), pnpm()] });
        expect(hint(null, without)).toEqual({
            text: 'Each build can take newer packages. Run npm install on your computer and push package-lock.json. Then Sokmo uses npm ci.',
        });
        expect(hint(null, without, 'pnpm')?.text).toContain('push pnpm-lock.yaml');
        expect(hint('npm ci', without)).toEqual({
            text: 'npm ci needs a package-lock.json, and your code has none.',
            use: 'npm install',
        });
    });
});
