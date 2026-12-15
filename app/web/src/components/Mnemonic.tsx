/**
 * A label's access-key letter, underlined while Alt is held (#723, AK-25). The letter is the
 * one the control's `data-access-key` names; without Alt the label is plain.
 */
export function Mnemonic({ text, letter }: { text: string; letter: string }) {
  const at = text.toLowerCase().indexOf(letter.toLowerCase());
  if (at < 0) return <>{text}</>;
  // One span for the whole word: inside a key (a flex box with a gap) a fragment would make the
  // underlined letter its own item, and the gap would split the word ("L ater").
  return (
    <span>
      {text.slice(0, at)}
      <u>{text[at]}</u>
      {text.slice(at + 1)}
    </span>
  );
}
