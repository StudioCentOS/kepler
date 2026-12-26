import { Fragment, jsxDEV as reactJsxDEV } from 'react/jsx-dev-runtime';
import { translated } from './jsx-runtime';

export { Fragment };
type Arguments = Parameters<typeof reactJsxDEV>;

export const jsxDEV = (type: Arguments[0], props: Arguments[1], ...rest: [Arguments[2], Arguments[3], Arguments[4]?, Arguments[5]?]): ReturnType<typeof reactJsxDEV> =>
  reactJsxDEV(type, translated(type, props as Record<string, unknown>), ...rest);
