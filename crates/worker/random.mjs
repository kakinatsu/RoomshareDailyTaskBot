export const entropy = {
  bytes(_purpose) {
    return crypto.getRandomValues(new Uint8Array(16));
  },
};

export function randomBytes(purpose) {
  return entropy.bytes(purpose);
}
