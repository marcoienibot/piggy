/** Takes the user to the search above a list, and returns whether the page has one. */
export function focusOnSearch() {
  // A draft can have a search too, but only for subreddits, in a form.
  const field = document.querySelector<HTMLInputElement>('main > [type="search"]');
  field?.focus();
  // Like with Tab, so that new words replace the old ones.
  field?.select();
  return field !== null;
}
