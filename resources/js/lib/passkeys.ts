import { HttpCancelledError } from '@inertiajs/core';

import { panelJson, responseStatus } from './panelHttp';
import { useSyncExternalStore } from 'react';

const never = () => () => {};

/** Known in the first render, so the passkey button does not push the page down a moment later. */
export function usePasskeySupport() {
    return useSyncExternalStore(
        never,
        () =>
            typeof PublicKeyCredential !== 'undefined' &&
            typeof navigator.credentials?.create === 'function' &&
            typeof navigator.credentials?.get === 'function',
        () => false,
    );
}

function decode(value: string) {
    return Uint8Array.from(atob(value.replace(/-/g, '+').replace(/_/g, '/')), (char) => char.charCodeAt(0));
}

function encode(value: ArrayBuffer) {
    return btoa(Array.from(new Uint8Array(value), (byte) => String.fromCharCode(byte)).join(''))
        .replace(/\+/g, '-')
        .replace(/\//g, '_')
        .replace(/=+$/, '');
}

function descriptor(key: PublicKeyCredentialDescriptorJSON): PublicKeyCredentialDescriptor {
    return { ...key, type: 'public-key', id: decode(key.id), transports: key.transports as AuthenticatorTransport[] };
}

function creation(options: PublicKeyCredentialCreationOptionsJSON): PublicKeyCredentialCreationOptions {
    if (PublicKeyCredential.parseCreationOptionsFromJSON)
        return PublicKeyCredential.parseCreationOptionsFromJSON(options);
    return {
        ...options,
        challenge: decode(options.challenge),
        user: { ...options.user, id: decode(options.user.id) },
        excludeCredentials: options.excludeCredentials?.map(descriptor),
    } as PublicKeyCredentialCreationOptions;
}

function request(options: PublicKeyCredentialRequestOptionsJSON): PublicKeyCredentialRequestOptions {
    if (PublicKeyCredential.parseRequestOptionsFromJSON)
        return PublicKeyCredential.parseRequestOptionsFromJSON(options);
    return {
        ...options,
        challenge: decode(options.challenge),
        allowCredentials: options.allowCredentials?.map(descriptor),
    } as PublicKeyCredentialRequestOptions;
}

function serialize(credential: Credential | null) {
    if (!(credential instanceof PublicKeyCredential)) throw new Error('No passkey was selected. Try again.');
    if (credential.toJSON) return JSON.stringify(credential.toJSON());
    const response = credential.response as AuthenticatorAttestationResponse | AuthenticatorAssertionResponse;
    return JSON.stringify({
        id: credential.id,
        rawId: encode(credential.rawId),
        type: credential.type,
        clientExtensionResults: credential.getClientExtensionResults(),
        response: {
            clientDataJSON: encode(response.clientDataJSON),
            ...('attestationObject' in response
                ? { attestationObject: encode(response.attestationObject), transports: response.getTransports?.() }
                : {
                      authenticatorData: encode(response.authenticatorData),
                      signature: encode(response.signature),
                      userHandle: response.userHandle && encode(response.userHandle),
                  }),
        },
    });
}

async function options<T>(url: string, signal: AbortSignal, secondFactor = false): Promise<T> {
    try {
        const { publicKey } = await panelJson<{ publicKey: T }>({
            method: 'post',
            url,
            signal,
            data: { second_factor: secondFactor },
        });
        if (!publicKey) throw new Error();
        return publicKey;
    } catch (error) {
        if (signal.aborted || error instanceof HttpCancelledError) throw error;
        if (responseStatus(error) === 429) throw new Error('Too many attempts. Please try again later.');
        throw new Error('Couldn’t start verification. Refresh the page and try again.');
    }
}

export async function addPasskey(signal: AbortSignal) {
    const json = await options<PublicKeyCredentialCreationOptionsJSON>('/settings/security/passkeys/options', signal);
    return serialize(await navigator.credentials.create({ publicKey: creation(json), signal }));
}

export async function getPasskey(signal: AbortSignal, mode: 'login' | 'conditional' | 'second' | 'confirm') {
    const json = await options<PublicKeyCredentialRequestOptionsJSON>(
        mode === 'confirm' ? '/confirm/passkey/options' : '/login/passkey/options',
        signal,
        mode === 'second',
    );
    return serialize(
        await navigator.credentials.get({
            publicKey: request(json),
            mediation: mode === 'conditional' ? 'conditional' : 'optional',
            signal,
        }),
    );
}

export function passkeyError(error: unknown) {
    if (error instanceof DOMException && error.name === 'InvalidStateError')
        return 'That passkey is already registered.';
    if (error instanceof DOMException && error.name === 'NotAllowedError')
        return 'The request ended without a passkey. Try again.';
    return error instanceof Error && error.name === 'Error'
        ? error.message
        : 'Couldn’t use that passkey. Try again, or choose another way.';
}
