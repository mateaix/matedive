/** WebKit may clear isComposing before the candidate-confirming Enter (229). */
export function defersIntentSubmit(
  event: { key: string; isComposing: boolean; keyCode: number },
  compositionActive: boolean,
): boolean {
  return event.key === 'Enter' && (compositionActive || event.isComposing || event.keyCode === 229);
}
