// React, if it is the one that this package is for. Every other module has it from
// here, so that this runs before the reconciler does: with another React that ends in
// an error about its insides, or in none. By the same reason nobody imports a name
// from 'react': one that an older React does not have is an error before any code runs.
import React from 'react';

/** The peer range in package.json. A patch of it is as good as another. */
const FOR = '~19.3.0';

const minor = (version) => version.replace('~', '').split('.', 2).join('.');
if (minor(React.version) !== minor(FOR)) {
  const error = new Error(
    `this is React ${React.version}, and this version of @able.online/aluminium-react works only with React ${minor(FOR)}. ` +
      `Install that: ${typeof Bun === 'undefined' ? 'npm install' : 'bun add'} react@${FOR}`,
  );
  // Nothing of the app's is in it.
  error.stack = error.message;
  throw error;
}

export { React };
