    // Hiding the keyboard keeps the last field's settings; go back to those of an ordinary field.
    void leaveSecretField() {
        if (!mIsSecure) {
            return;
        }
        mIsSecure = false;
        BaseInputConnection.removeComposingSpans(mEditable);
        mEditable.clear();
        Selection.setSelection(mEditable, 0);
        InputMethodManager imm = (InputMethodManager) getContext().getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm != null) {
            imm.restartInput(this);
        }
    }

