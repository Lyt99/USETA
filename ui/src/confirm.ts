// Tauri replaces window.confirm with an asynchronous native dialog.
export async function confirmAction(message: string): Promise<boolean> {
  return await window.confirm(message);
}
