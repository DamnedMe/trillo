// The key of a call.
//
// Every member of a chat derives the same 32 bytes from the chat's MLS
// group (`Client::call_key`). The desktop app hands them to LiveKit as they
// are, and LiveKit's native library stretches them with PBKDF2 into the
// AES-GCM key of the frames. LiveKit's own provider for browsers does that
// only for a passphrase typed as text, and treats bytes another way (HKDF):
// two devices would then hold different keys and hear noise. So the bytes
// are imported here as PBKDF2 material, exactly as the desktop's are.

import { BaseKeyProvider } from 'livekit-client';

export class ChatKeyProvider extends BaseKeyProvider {
  constructor() {
    // One key for everybody in the call. A frame that does not decrypt
    // never makes the key "wrong", and nobody ratchets it forward: it
    // comes from the chat, not from the call.
    super({ sharedKey: true, ratchetWindowSize: 0, failureTolerance: -1 });
  }

  async setKey(key: Uint8Array<ArrayBuffer>): Promise<void> {
    const material = await crypto.subtle.importKey('raw', key, 'PBKDF2', false, ['deriveBits', 'deriveKey']);
    this.onSetEncryptionKey(material);
  }
}

/** The 32 bytes the engine wrote as 64 hex digits. */
export function keyBytes(hex: string): Uint8Array<ArrayBuffer> {
  if (!/^[0-9a-f]{64}$/.test(hex)) throw new Error('chiave della chiamata non valida');
  const bytes = new Uint8Array(32);
  for (let i = 0; i < 32; i++) bytes[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  return bytes;
}
