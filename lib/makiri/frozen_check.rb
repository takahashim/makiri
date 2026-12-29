# frozen_string_literal: true

module Makiri
  # The check a mutator written in Ruby makes first, as the extension's own do:
  # a frozen receiver is refused before any argument is looked at. A mutator
  # that always calls another one on itself, as Node#add_class does, has the
  # check from that one. Document#title= writes into the <title>, which is not
  # frozen with the Document, so it must ask for itself.
  # spec/frozen_receiver_spec.rb calls every public mutator on a frozen object.
  module FrozenCheck
    private

    # @raise [FrozenError] the extension's own, when this object is frozen
    def check_frozen
      raise FrozenError.new("can't modify frozen #{self.class}", receiver: self) if frozen?
    end
  end
  # Mixed in by Makiri's own classes; not API.
  private_constant :FrozenCheck
end
