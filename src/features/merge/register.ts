import { provide } from '@/services';
import './controller';
import './merge.css';
import { resolveConflicts } from './resolve';
import { mergePatchConflicts } from './patch';

provide({
  resolveConflicts,
  resolvePatchConflicts: mergePatchConflicts,
});
