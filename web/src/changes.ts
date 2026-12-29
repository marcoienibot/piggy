/** For example "1 change is" or "2 changes are". */
export function changes(count: number, one: string, many: string) {
  return count === 1 ? `1 change ${one}` : `${count} changes ${many}`;
}
