// The OS's file manager, by the name its users know. The webview's user agent names the
// platform it was built for, so there is nothing to ask the shell for.
export function fileManager(userAgent = navigator.userAgent): string {
  if (/Macintosh|Mac OS X/.test(userAgent)) return 'Finder'
  if (/Windows/.test(userAgent)) return 'Explorer'
  return 'file manager'
}
