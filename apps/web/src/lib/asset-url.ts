export const PUBLIC_ASSET_ORIGIN = "https://static.fastrepl.com";

export function assetUrl(path: string): string {
  return /^(?:char|grail|fastrepl)\//.test(path)
    ? `${PUBLIC_ASSET_ORIGIN}/${path}`
    : path;
}
