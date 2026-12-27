// @vitest-environment happy-dom
import { act, type ComponentProps } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { NewSiteBuild } from './NewSiteBuild';

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it.each([
    [true, true, 'Each push to staging builds there'],
    [true, false, 'does not build staging yet'],
    [true, null, 'Check that your build file builds staging'],
    [false, null, 'Add it to your repository once'],
])('promises a build of each push only when GitHub makes one: %s %s', (hasFile, buildsBranch, said) => {
    act(() =>
        root.render(
            <NewSiteBuild
                value="github"
                onChange={() => {}}
                suggested="github"
                refusal={null}
                hasFile={hasFile}
                buildsBranch={buildsBranch}
                branch="staging"
                server="fra-app-1"
            />,
        ),
    );
    const text = document.body.textContent!;
    expect(text).toContain(said);
    expect(text.includes('Each push to')).toBe(buildsBranch === true);
});

it('says shortly what builds the frontend on the server', () => {
    const show = (frontend?: ComponentProps<typeof NewSiteBuild>['frontend'], warning: string | null = null) => {
        act(() =>
            root.render(
                <NewSiteBuild
                    value="server"
                    onChange={() => {}}
                    suggested="server"
                    refusal={null}
                    warning={warning}
                    frontend={frontend}
                    hasFile={false}
                    branch="main"
                    server="fra-app-1"
                />,
            ),
        );
        return document.body.textContent!;
    };
    expect(show()).not.toContain('Found:');
    expect(show({ library: 'react', node: '26', manager: 'npm' })).toContain('Found: React, npm, Node.js 26');
    expect(show({ library: null, node: '24.11.1', manager: 'yarn' })).toContain('Found: Yarn, Node.js 24.11.1');
    expect(show({ library: 'vue', node: '26', manager: 'npm' }, 'It needs 1 GB.')).toContain('It needs 1 GB.');
});
