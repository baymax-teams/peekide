import { Compartment, EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { expect, it } from 'vitest';
import { lineStatusExtension } from './lineStatus';

it('标记换了一套之后，旧的那套还没画完的不再画出来', () => {
  const slot = new Compartment();
  const marks = () => lineStatusExtension(() => ({ onOpen() {}, onStep: () => false, onRollback: () => false }) as any);
  const view = new EditorView({ state: EditorState.create({ doc: 'a\nb', extensions: [slot.of(marks())] }), parent: document.body });
  const column = document.createElement('div');
  column.className = 'ged-lst';
  view.scrollDOM.prepend(column);
  view.dispatch({ effects: slot.reconfigure(marks()) });
  (view as any).measure();
  expect(view.dom.querySelectorAll('.ged-lst-layer')).toHaveLength(1);
  view.dispatch({ effects: slot.reconfigure([]) });
  (view as any).measure();
  expect(view.dom.querySelectorAll('.ged-lst-layer')).toHaveLength(0);
  view.destroy();
});
