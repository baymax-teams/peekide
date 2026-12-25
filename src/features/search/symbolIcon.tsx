/** 定义的类别标记：一个带颜色的字母，一眼分出类、方法与字段。 */
import type { SymbolKind } from '@/api/contract';
import { tr } from '@/i18n';

const LETTER: Record<SymbolKind, string> = {
  class: 'C', interface: 'I', enum: 'E', record: 'R', struct: 'S', trait: 'T', object: 'O', module: 'M', type: 'T',
  function: 'ƒ', method: 'm', field: 'f', constant: 'c', statement: 'Q', heading: '#',
};
export const kindName = (k: SymbolKind): string =>
  ({
    class: tr('Class', '类'), interface: tr('Interface', '接口'), enum: tr('Enum', '枚举'), record: 'Record', struct: tr('Struct', '结构体'), trait: 'Trait', object: tr('Object', '对象'),
    module: tr('Module', '模块'), type: tr('Type', '类型'), function: tr('Function', '函数'), method: tr('Method', '方法'), field: tr('Field', '字段'), constant: tr('Constant', '常量'),
    statement: tr('SQL Statement', 'SQL 语句'), heading: tr('Heading', '标题'),
  })[k];

export const SymbolIcon = ({ kind }: { kind: SymbolKind }) => <span className={`sym sym-${kind}`} aria-hidden>{LETTER[kind]}</span>;
