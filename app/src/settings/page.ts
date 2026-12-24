// What every pane of the settings uses.

export const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** After an update macOS asks the user before it opens the keychain: say what is being waited for. */
export async function whenKeychainAnswers<T>(answer: Promise<T>, waiting: () => void): Promise<T> {
  const timer = setTimeout(waiting, 1000);
  try {
    return await answer;
  } finally {
    clearTimeout(timer);
  }
}
