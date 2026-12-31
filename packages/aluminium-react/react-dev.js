// 'react' as an app's own modules get it in dev mode: a context that they make at
// the top level is the same one after a reload, so what is below its provider keeps
// its state. Nothing else is another.
import React from 'react';
import { createContext } from './refresh.js';

export * from 'react';
export { createContext };
export default { ...React, createContext };
