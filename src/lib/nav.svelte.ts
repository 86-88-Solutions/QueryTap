// A tiny way for a view to send the user to another part of the app.
export const nav = $state({ view: '', settingsSection: '' });

export function openSettings(section: string) {
  nav.settingsSection = section;
  nav.view = 'settings';
}
